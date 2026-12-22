use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_owns_a_project;
use crate::features::agents::set_registry_name_request::SetRegistryNameRequest;
use crate::features::projects::set_registry_domain_request::SetRegistryDomainRequest;
use crate::features::projects::{node_user_set_registry_domain, tenant_user_set_registry_domain};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::projects;

/// An owner's. **Taking away a name it has asks first**: whatever pushes
/// to the old name, and every node pulling from it, stops finding it.
/// Who may reach the registry is its list, which is a person's.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetRegistryNameRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, allowed) = agent_owns_a_project::run(database, agent, &asked.project).await?;
    let wanted = asked
        .domain
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let held = projects::registry_domain(database, &project.id)
        .await
        .map_err(|error| error.to_string())?;
    if let (Some(was), false) = (&held, confirmed) {
        if wanted != Some(was.as_str()) {
            return Ok(AgentActedResponse::Ask(format!(
                "Stop the registry of project \"{}\" answering at {was}{}? Accepting applies \
                 at once: a push or a pull under the old name finds nothing there.",
                project.slug,
                match wanted {
                    Some(name) => format!(", and answer at {name} instead"),
                    None => ", and push it under the node's own name".to_string(),
                }
            )));
        }
    }
    let request = SetRegistryDomainRequest {
        domain: wanted.map(str::to_string),
    };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_set_registry_domain::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
        false => {
            tenant_user_set_registry_domain::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(match wanted {
        Some(name) => format!(
            "The registry of project \"{}\" answers at {name}. Who may reach it is its list, \
             set by a person at {}/projects/{}/settings.",
            project.slug, agent.connection.issuer, project.slug
        ),
        None => format!(
            "Project \"{}\" is pushed to under the node's own name again.",
            project.slug
        ),
    }))
}
