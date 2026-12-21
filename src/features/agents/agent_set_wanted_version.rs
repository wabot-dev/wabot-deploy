use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_node;
use crate::features::agents::set_wanted_version_request::SetWantedVersionRequest;
use crate::features::network::node_user_set_wanted_version;

/// Asked first when it names a release: that node installs it and
/// restarts itself, and a release may restart what it runs.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetWantedVersionRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let node = agent_finds_a_node::run(database, agent, &asked.node, AgentLevel::Control).await?;
    let wanted = asked.version.as_deref().unwrap_or_default().trim();
    if !wanted.is_empty() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Ask node \"{}\" to be on release {wanted}? It installs it and restarts itself; \
             what a release restarts of what it runs is in that release's notes.",
            node.name
        )));
    }
    node_user_set_wanted_version::run(database, &agent.account, &node.id, wanted).await?;
    Ok(AgentActedResponse::Done(match wanted.is_empty() {
        true => format!("No release is asked of node \"{}\" any more.", node.name),
        false => format!(
            "Node \"{}\" was asked to be on {wanted}. list_nodes shows the version it says it \
             runs once it has.",
            node.name
        ),
    }))
}
