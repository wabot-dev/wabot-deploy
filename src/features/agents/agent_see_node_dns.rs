use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::node_dns_seen_response::{
    HeldZoneSaid, ListeningSaid, NodeDnsSeenResponse, OwnNameSaid,
};
use crate::features::dns::node_user_see_dns;

/// A project's zones are not here: each is read through its project, by
/// whoever holds something on it. What is listed is what no project
/// holds.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
) -> Result<NodeDnsSeenResponse, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Queries).await?;
    let table = container.try_resolve::<crate::infra::dns::Zones>().ok();
    let seen = node_user_see_dns::run(database, table.as_deref(), &agent.account).await?;
    Ok(NodeDnsSeenResponse {
        answers_dns: seen.provides_dns,
        listening: seen
            .listening
            .into_iter()
            .map(|listening| ListeningSaid {
                address: listening.address.to_string(),
                refused: listening.refused,
            })
            .collect(),
        declared_names: seen.declared,
        answers_as: seen
            .answers_as
            .into_iter()
            .map(|own| OwnNameSaid {
                name: own.name,
                addresses: own.addresses,
                leads_here: own.here,
            })
            .collect(),
        zones_in_no_project: seen
            .held
            .into_iter()
            .map(|zone| HeldZoneSaid {
                zone: zone.name,
                sent_by: zone.sent_by,
                records: zone.records,
                answered_by_this_node: zone.answered_here,
            })
            .collect(),
    })
}
