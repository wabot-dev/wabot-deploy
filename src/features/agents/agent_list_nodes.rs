use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::nodes_listed_response::{NodeListed, NodesListedResponse};
use crate::infra::clock::now_ms;

pub async fn run(database: &SqliteDatabase, agent: &Agent) -> Result<NodesListedResponse, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Queries).await?;
    let now = now_ms();
    let nodes = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|node| NodeListed {
            this_node: node.is_self,
            kind: node.kind.as_str(),
            endpoint: node.endpoint,
            overlay_address: node.overlay_ip,
            version: node.version,
            last_seen_seconds_ago: node.last_seen_at.map(|seen| (now - seen).max(0) / 1000),
            allows: node.allows.iter().map(|allowed| allowed.name()).collect(),
            draining_for_seconds: node.draining_at.map(|since| (now - since).max(0) / 1000),
            name: node.name,
            node: node.id,
        })
        .collect();
    Ok(NodesListedResponse { nodes })
}
