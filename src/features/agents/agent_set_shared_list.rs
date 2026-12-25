use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::set_shared_list_request::SetSharedListRequest;
use crate::features::projects::set_allowlist_set_request::SetAllowlistSetRequest;
use crate::features::projects::{node_user_set_allowlist_set, tenant_user_set_allowlist_set};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{access, allowlist_sets, services};

/// A shared list, whole. **Asked first when a service takes it and whom
/// it lets in changes**, naming those services: it applies to each at
/// once. One no service takes changes nothing anywhere, and is written.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetSharedListRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let project = reach.project;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let Some(set) = allowlist_sets::find(database, &project.id, asked.list.trim())
        .await
        .map_err(said)?
    else {
        return Err(format!(
            "Project \"{}\" has no shared list \"{}\". describe_project lists the ones it has.",
            project.slug, asked.list
        ));
    };
    let wanted = Allowlist::of_entries(&asked.lets_in)?;
    let mut taken_by = Vec::new();
    for service_id in allowlist_sets::services_using(database, &set.id)
        .await
        .map_err(said)?
    {
        if let Some(service) = services::find(database, &service_id).await.map_err(said)? {
            taken_by.push(service.slug);
        }
    }
    if !taken_by.is_empty() && set.list.networks() != wanted.networks() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Replace the shared list \"{}\" of project \"{}\"? It lets in {} now and would let \
             in {}. It is taken by {}, and applies to each at once, with no deployment.",
            set.name,
            project.slug,
            set.list.in_words(),
            wanted.in_words(),
            taken_by.join(", ")
        )));
    }
    let allowed = access::of(database, &agent.account, &project.id)
        .await
        .map_err(said)?;
    let request = SetAllowlistSetRequest { list: wanted };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_set_allowlist_set::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &set.name,
                &request,
            )
            .await
        }
        false => {
            tenant_user_set_allowlist_set::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &set.name,
                &request,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(format!(
        "The shared list \"{}\" lets in {} now{}.",
        set.name,
        request.list.in_words(),
        match taken_by.is_empty() {
            true => "; no service takes it".to_string(),
            false => format!(", for {}", taken_by.join(", ")),
        }
    )))
}
