use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_owns_a_project;
use crate::features::agents::project_named_request::ProjectNamedRequest;
use crate::features::projects::{node_user_delete_project, tenant_user_delete_project};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{services, zones};

/// An owner's, asked first, and **never a project that keeps a managed
/// database or a store**: what goes with one is its data, and the
/// console asks for more than a yes before it does that. The same line
/// `delete_service` draws, so a project is not a way round it.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    deployer: &Deployer,
    agent: &Agent,
    asked: &ProjectNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, allowed) = agent_owns_a_project::run(database, agent, &asked.project).await?;
    let held = services::all(database, Some(&project.id))
        .await
        .map_err(|error| error.to_string())?;
    let managed: Vec<&str> = held
        .iter()
        .filter(|service| service.kind.is_managed())
        .map(|service| service.slug.as_str())
        .collect();
    if !managed.is_empty() {
        return Err(format!(
            "Project \"{}\" keeps {}: deleting it deletes their data, and that is done in the \
             console, at {}/projects/{}/settings.",
            project.slug,
            managed.join(", "),
            agent.connection.issuer,
            project.slug
        ));
    }
    if !confirmed {
        let zones = zones::of_project(database, &project.id)
            .await
            .map_err(|error| error.to_string())?
            .len();
        let mut goes = Vec::new();
        match held.as_slice() {
            [] => {}
            [only] => goes.push(format!(
                "its service {} with its containers, volumes and data",
                only.slug
            )),
            several => goes.push(format!(
                "its {} services ({}) with their containers, volumes and data",
                several.len(),
                several
                    .iter()
                    .map(|service| service.slug.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        }
        match zones {
            0 => {}
            1 => goes.push("its DNS zone".to_string()),
            many => goes.push(format!("its {many} DNS zones")),
        }
        goes.push("its shared variables and lists".to_string());
        goes.push("its push tokens".to_string());
        return Ok(AgentActedResponse::Ask(format!(
            "Delete the project \"{}\"? Accepting deletes it for good: {} and what everybody \
             was granted on it.",
            project.slug,
            goes.join(", ")
        )));
    }
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_delete_project::run(
                database,
                container,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &project.slug,
            )
            .await
        }
        false => {
            tenant_user_delete_project::run(
                database,
                container,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &project.slug,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(format!(
        "The project \"{}\" is deleted.",
        project.slug
    )))
}
