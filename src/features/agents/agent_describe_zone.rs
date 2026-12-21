use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::dns_zone::DnsZone;
use crate::domain::entities::project::Project;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_zone;
use crate::features::agents::zone_described_response::{
    DelegationSaid, RecordSaid, ZoneDescribedResponse,
};
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::agents::zones_listed_response::NameServerSaid;
use crate::features::dns::describe_zone_command::DescribeZone;
use crate::infra::clock::now_ms;

const DNS_IS_OFF: &str = "DNS is off on this node, so it answers for no zone. The node's \
     operator turns it on in the console, under the node's Capabilities.";
const NOT_A_SERVER: &str = "This node is not one of the zone's name servers. The node's \
     operator chooses them, on the zone's page in the console.";

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ZoneNamedRequest,
) -> Result<ZoneDescribedResponse, String> {
    let (project, zone) =
        agent_finds_a_zone::run(database, agent, asked, AgentLevel::Queries).await?;
    described(database, &project, &zone).await
}

/// Who answers for a zone is the machine's operator's to choose, so no
/// node is offered here: an agent is told the names, as an organisation
/// is.
pub async fn described(
    database: &SqliteDatabase,
    project: &Project,
    zone: &DnsZone,
) -> Result<ZoneDescribedResponse, String> {
    let seen = DescribeZone {
        zone,
        offer_servers: false,
        editable: false,
    }
    .run(database)
    .await?;
    let now = now_ms();
    Ok(ZoneDescribedResponse {
        project: project.slug.clone(),
        zone: seen.name,
        serial: seen.serial,
        answered_by_this_node: seen.answered_here,
        unanswered_because: match (seen.provides_dns, seen.answered_here) {
            (false, _) => Some(DNS_IS_OFF),
            (true, false) => Some(NOT_A_SERVER),
            (true, true) => None,
        },
        name_servers: seen
            .name_servers
            .into_iter()
            .map(|server| NameServerSaid {
                name: server.name,
                addresses: server.addresses,
            })
            .collect(),
        delegation: seen.delegation.map(|delegation| DelegationSaid {
            status: delegation.status.as_str(),
            registrar_lists: delegation.delegated,
            why_unknown: delegation.reason,
            checked_seconds_ago: (now - delegation.checked_at).max(0) / 1000,
        }),
        records: seen
            .records
            .into_iter()
            .map(|record| RecordSaid {
                record: record.id,
                name: record.name,
                fqdn: record.fqdn,
                kind: record.kind,
                value: record.value,
                priority: record.priority,
                ttl: record.ttl,
            })
            .collect(),
    })
}
