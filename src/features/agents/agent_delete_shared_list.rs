use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::shared_list_named_request::SharedListNamedRequest;
use crate::features::projects::{node_user_delete_allowlist_set, tenant_user_delete_allowlist_set};
use crate::infra::repositories::{access, allowlist_sets};

/// Refused while a service takes it, as the console refuses, and that
/// before anybody is asked. One nobody takes is asked for all the same:
/// its entries and their notes go with it.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SharedListNamedRequest,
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
    let taken = !allowlist_sets::services_using(database, &set.id)
        .await
        .map_err(said)?
        .is_empty();
    if !taken && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Delete the shared list \"{}\" of project \"{}\"? It lets in {}, and no service \
             takes it.",
            set.name,
            project.slug,
            set.list.in_words()
        )));
    }
    let allowed = access::of(database, &agent.account, &project.id)
        .await
        .map_err(said)?;
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_delete_allowlist_set::run(
                database,
                &agent.account,
                &project,
                &allowed,
                &set.name,
            )
            .await
        }
        false => {
            tenant_user_delete_allowlist_set::run(
                database,
                &agent.account,
                &project,
                &allowed,
                &set.name,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(format!(
        "The shared list \"{}\" is deleted.",
        set.name
    )))
}
