use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_node;
use crate::features::agents::node_named_request::NodeNamedRequest;
use crate::features::network::node_user_forget_node;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &NodeNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let node = agent_finds_a_node::run(database, agent, &asked.node, AgentLevel::Control).await?;
    if node.is_self {
        return Err("That is this node, and a node does not forget itself.".into());
    }
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Forget node \"{}\"? This node stops knowing it: nothing more is sent to it or \
             taken from it, and what it ran for this one is no longer reached. It comes back \
             only by joining again.",
            node.name
        )));
    }
    node_user_forget_node::run(database, &agent.account, &node.id).await?;
    Ok(AgentActedResponse::Done(format!(
        "Node \"{}\" is forgotten.",
        node.name
    )))
}
