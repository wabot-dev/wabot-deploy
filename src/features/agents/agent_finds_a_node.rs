//! The node an agent named, on a network it holds enough of.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::infra::network::Node;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    node: &str,
    needed: AgentLevel,
) -> Result<Node, String> {
    agent_reaches_the_node::run(database, agent, needed).await?;
    crate::infra::network::find(database, node.trim())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            format!("This network has no node \"{node}\". list_nodes gives the ones it has.")
        })
}
