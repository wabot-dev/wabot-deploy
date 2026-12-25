use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::domain::values::slug::Slug;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::make_shared_list_request::MakeSharedListRequest;
use crate::features::projects::create_allowlist_set_request::CreateAllowlistSetRequest;
use crate::features::projects::{node_user_create_allowlist_set, tenant_user_create_allowlist_set};
use crate::infra::repositories::access;

/// Nothing is asked: a list no service takes lets nobody in anywhere.
/// Giving it to a service is what asks.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &MakeSharedListRequest,
) -> Result<String, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let project = reach.project;
    let allowed = access::of(database, &agent.account, &project.id)
        .await
        .map_err(|error| error.to_string())?;
    let request = CreateAllowlistSetRequest {
        name: Slug::of(&asked.name),
        list: Allowlist::of_entries(&asked.lets_in)?,
    };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_create_allowlist_set::run(
                database,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
        false => {
            tenant_user_create_allowlist_set::run(
                database,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
    }?;
    Ok(format!(
        "The shared list \"{}\" is made in project \"{}\", letting in {}. No service takes it \
         yet: set_service_shared_lists gives it to one.",
        request.name.as_str(),
        project.slug,
        request.list.in_words()
    ))
}
