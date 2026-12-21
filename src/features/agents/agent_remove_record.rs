use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::act_on_record_request::ActOnRecordRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_zone;
use crate::features::agents::record_changed_response::RecordChangedResponse;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::dns::remove_record_command::RemoveRecord;
use crate::infra::repositories::zones;

/// How much of a value the question quotes: a DKIM key is four thousand
/// characters, and the question is read by a person.
const QUOTED: usize = 80;

pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &ActOnRecordRequest,
) -> Result<AgentActedResponse<RecordChangedResponse>, String> {
    let named = ZoneNamedRequest {
        project: asked.project.clone(),
        zone: asked.zone.clone(),
    };
    let (project, zone) =
        agent_finds_a_zone::run(database, agent, &named, AgentLevel::Control).await?;
    let record = zones::records(database, &zone)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|record| record.id == asked.record.trim())
        .ok_or_else(|| {
            format!(
                "Zone \"{}\" has no record \"{}\". describe_zone lists its records with the id \
                 of each.",
                zone.name, asked.record
            )
        })?;
    let said = format!(
        "{} {}",
        record.data.kind().name(),
        record.name.fqdn(&zone.name)
    );
    if !asked.confirmed {
        let value = record.data.value();
        let quoted: String = value.chars().take(QUOTED).collect();
        return Ok(AgentActedResponse::Ask(format!(
            "Remove the record {said} → {quoted}{} from zone \"{}\" of project \"{}\"? Accepting \
             stops these name servers answering it: what is reached by that name stops being \
             found as resolvers forget it.",
            match quoted.len() < value.len() {
                true => "…",
                false => "",
            },
            zone.name,
            project.slug
        )));
    }
    RemoveRecord {
        zone: &zone,
        record_id: &record.id,
    }
    .run(database, container)
    .await?;
    Ok(AgentActedResponse::Done(RecordChangedResponse {
        say: format!("{said} is removed from zone \"{}\".", zone.name),
        record: said,
    }))
}
