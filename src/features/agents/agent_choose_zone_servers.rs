use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::choose_zone_servers_request::ChooseZoneServersRequest;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::agents::{agent_finds_a_zone, agent_reaches_the_node};
use crate::features::dns::node_user_set_zone_servers;
use crate::features::dns::set_zone_servers_request::SetZoneServersRequest;
use crate::infra::repositories::zones;

/// The operator's, so it needs the node — **and the zone is a project's,
/// so it needs that too**: holding the node opens no project, and a zone
/// of one closed to agents is one this cannot name.
///
/// Asked first when it takes a node away: that node stops answering for
/// the zone while a registrar may still send resolvers to it.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &ChooseZoneServersRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let named = ZoneNamedRequest {
        project: asked.project.clone(),
        zone: asked.zone.clone(),
    };
    let (project, zone) =
        agent_finds_a_zone::run(database, agent, &named, AgentLevel::Queries).await?;
    let servers: Vec<String> = asked
        .servers
        .iter()
        .map(|server| server.trim().to_string())
        .filter(|server| !server.is_empty())
        .collect();
    let taken: Vec<String> = zones::servers(database, &zone.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|chosen| !servers.contains(chosen))
        .collect();
    if !taken.is_empty() && !servers.is_empty() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Stop {} answering for zone \"{}\" of project \"{}\"? A registrar that still \
             lists it for the domain sends some resolvers to a node that no longer answers.",
            taken.join(", "),
            zone.name,
            project.slug
        )));
    }
    let request = SetZoneServersRequest {
        project: project.slug.clone(),
        zone: zone.name.to_string(),
        servers: servers.clone(),
    };
    node_user_set_zone_servers::run(database, container, &agent.account, &request).await?;
    Ok(AgentActedResponse::Done(format!(
        "Zone \"{}\" is answered by: {}. describe_zone gives the names its registrar has to \
         list now.",
        zone.name,
        servers.join(", ")
    )))
}
