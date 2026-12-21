use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_node;
use crate::features::agents::node_named_request::NodeNamedRequest;
use crate::features::network::node_drained_response::NodeDrainedResponse;
use crate::features::network::node_user_drain_node;
use crate::infra::deploy::Deployer;

/// Always asked: a drain moves what every project keeps on that node,
/// the ones an agent cannot see included.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &NodeNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let node = agent_finds_a_node::run(database, agent, &asked.node, AgentLevel::Control).await?;
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Drain node \"{}\"? Every copy it runs is moved to another node, for every \
             project, those closed to agents included, and nothing new is placed on it. A copy \
             that keeps a volume is not moved.",
            node.name
        )));
    }
    let drained =
        node_user_drain_node::run(database, deployer, &agent.account, &node.id, true).await?;
    Ok(AgentActedResponse::Done(match drained {
        NodeDrainedResponse::Moved { moved, refused } => format!(
            "Node \"{}\" is draining: {moved} copies were moved off it.{} \
             return_node_to_service puts it back.",
            node.name,
            match refused.is_empty() {
                true => String::new(),
                false => format!(" Not moved: {}.", refused.join("; ")),
            }
        ),
        NodeDrainedResponse::BackInService => format!("Node \"{}\" is in service.", node.name),
    }))
}
