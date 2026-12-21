use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::capability::Capability;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::node_seen_response::NodeSeenResponse;
use crate::infra::network::capability;
use crate::infra::node::settings;
use crate::infra::repositories::tenants;

pub async fn run(database: &SqliteDatabase, agent: &Agent) -> Result<NodeSeenResponse, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Queries).await?;
    let nodes = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let me = nodes
        .iter()
        .find(|node| node.is_self)
        .ok_or("this node does not know its own id yet — restart it once")?;
    let mut provides = Vec::new();
    for offered in Capability::ALL {
        if capability::provides(database, offered).await {
            provides.push(offered.name());
        }
    }
    Ok(NodeSeenResponse {
        node: me.id.clone(),
        name: me.name.clone(),
        version: env!("CARGO_PKG_VERSION"),
        domain: settings::domain(database).await,
        provides,
        owns: capability::owns(database).await,
        acme: settings::acme_enabled(database).await,
        nodes_in_the_network: nodes.len(),
        organisations: tenants::all(database)
            .await
            .map_err(|error| error.to_string())?
            .len(),
    })
}
