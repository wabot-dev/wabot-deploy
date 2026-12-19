use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::service_named_request::ServiceNamedRequest;

/// For a value the agent must not know: where its person types it. The
/// page is the console's own and wants their session, so the link gives
/// nothing to whoever else reads it, and the value never crosses the
/// chat.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ServiceNamedRequest,
) -> Result<String, String> {
    let (project, service) =
        agent_finds_a_service::run(database, agent, asked, AgentLevel::Control).await?;
    Ok(format!(
        "Ask {} to open {}/projects/{}/services/{}/settings/environment and type the value \
         there. Do not ask them to paste it here. describe_service says when the name is set.",
        agent.account.username, agent.connection.issuer, project.slug, service.slug
    ))
}
