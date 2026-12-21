use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::act_on_zone_request::ActOnZoneRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_zone;
use crate::features::agents::zone_changed_response::ZoneChangedResponse;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::dns::delete_zone_command::DeleteZone;
use crate::infra::repositories::zones;

pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &ActOnZoneRequest,
) -> Result<AgentActedResponse<ZoneChangedResponse>, String> {
    let named = ZoneNamedRequest {
        project: asked.project.clone(),
        zone: asked.zone.clone(),
    };
    let (project, zone) =
        agent_finds_a_zone::run(database, agent, &named, AgentLevel::Control).await?;
    if !asked.confirmed {
        let records = zones::records(database, &zone)
            .await
            .map_err(|error| error.to_string())?
            .len();
        return Ok(AgentActedResponse::Ask(format!(
            "Delete the zone \"{}\" of project \"{}\"? Accepting deletes it with its {records} \
             record{}: every name under it stops being answered by these name servers.",
            zone.name,
            project.slug,
            match records {
                1 => "",
                _ => "s",
            }
        )));
    }
    DeleteZone { zone: &zone }.run(database, container).await?;
    Ok(AgentActedResponse::Done(ZoneChangedResponse {
        say: format!("Zone \"{}\" is deleted.", zone.name),
        zone: zone.name.to_string(),
    }))
}
