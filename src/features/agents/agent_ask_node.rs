use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_node;
use crate::features::agents::ask_node_request::AskNodeRequest;
use crate::features::network::node_user_ask_node_once;
use crate::infra::network::errand::Action;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &AskNodeRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let node = agent_finds_a_node::run(database, agent, &asked.node, AgentLevel::Control).await?;
    let action = match asked.action.as_str() {
        "restart" => Action::Restart,
        "back_up" => Action::BackUp,
        _ => return Err("action is \"restart\" or \"back_up\"".into()),
    };
    if action == Action::Restart && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Ask node \"{}\" to restart its wabot-deploy service? Its containers keep running \
             through it; its console and what it routes are away while it comes back.",
            node.name
        )));
    }
    let said = match action {
        Action::Restart => "to restart",
        _ => "to take a backup now",
    };
    node_user_ask_node_once::run(database, &agent.account, &node.id, action).await?;
    Ok(AgentActedResponse::Done(format!(
        "Node \"{}\" was asked {said}. It does when it next collects its instructions.",
        node.name
    )))
}
