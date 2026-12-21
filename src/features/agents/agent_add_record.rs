use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::record_data::RecordKind;
use crate::domain::values::record_name::RecordName;
use crate::features::agents::agent_finds_a_zone;
use crate::features::agents::put_record_request::PutRecordRequest;
use crate::features::agents::record_changed_response::RecordChangedResponse;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::dns::add_record_command::AddRecord;
use crate::features::dns::add_record_request::AddRecordRequest;

pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &PutRecordRequest,
) -> Result<RecordChangedResponse, String> {
    let named = ZoneNamedRequest {
        project: asked.project.clone(),
        zone: asked.zone.clone(),
    };
    let (project, zone) =
        agent_finds_a_zone::run(database, agent, &named, AgentLevel::Control).await?;
    let request = AddRecordRequest {
        project: project.slug.clone(),
        zone: zone.name.to_string(),
        name: asked.name.clone().unwrap_or_default(),
        kind: asked.kind.clone(),
        value: asked.value.clone(),
        priority: asked
            .priority
            .map(|priority| priority.to_string())
            .unwrap_or_default(),
        ttl: asked.ttl.map(|ttl| ttl.to_string()).unwrap_or_default(),
    };
    AddRecord {
        zone: &zone,
        asked: &request,
    }
    .run(database, container)
    .await?;

    let kind = RecordKind::parse(&request.kind)?.name();
    let fqdn = RecordName::parse(&request.name, &zone.name)?.fqdn(&zone.name);
    Ok(RecordChangedResponse {
        say: format!(
            "{kind} {fqdn} is in zone \"{}\" of project \"{}\". describe_zone lists the zone's \
             records.",
            zone.name, project.slug
        ),
        record: format!("{kind} {fqdn}"),
    })
}
