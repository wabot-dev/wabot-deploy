use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_node;
use crate::features::agents::node_named_request::NodeNamedRequest;
use crate::features::network::node_user_drain_node;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &NodeNamedRequest,
) -> Result<String, String> {
    let node = agent_finds_a_node::run(database, agent, &asked.node, AgentLevel::Control).await?;
    node_user_drain_node::run(database, deployer, &agent.account, &node.id, false).await?;
    Ok(format!(
        "Node \"{}\" is back in service: copies may be placed on it again. What was moved off \
         it stays where it went.",
        node.name
    ))
}
