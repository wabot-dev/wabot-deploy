use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::capability::Capability;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::project_named_request::ProjectNamedRequest;
use crate::features::agents::zones_listed_response::{
    NameServerSaid, ZoneListed, ZonesListedResponse,
};
use crate::features::dns::describe_zones_command::DescribeZones;
use crate::infra::network::capability;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ProjectNamedRequest,
) -> Result<ZonesListedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Queries).await?;
    let seen = DescribeZones {
        project: &reach.project,
        editable: false,
    }
    .run(database)
    .await?;
    Ok(ZonesListedResponse {
        project: reach.project.slug,
        this_node_answers_dns: capability::provides(database, Capability::Dns).await,
        zones: seen
            .zones
            .into_iter()
            .map(|zone| ZoneListed {
                zone: zone.name,
                records: zone.records,
                answered_by_this_node: zone.answered_here,
            })
            .collect(),
        name_servers_for_a_new_zone: seen
            .name_servers
            .into_iter()
            .map(|server| NameServerSaid {
                name: server.name,
                addresses: server.addresses,
            })
            .collect(),
    })
}
