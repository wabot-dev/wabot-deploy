//! The zone an agent named, in a project it holds enough on.
//!
//! A zone of another project answers as one that does not exist, as it
//! does for a person: nobody learns which domains a project they are not
//! in keeps.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::dns_zone::DnsZone;
use crate::domain::entities::project::Project;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::infra::repositories::zones;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ZoneNamedRequest,
    needed: AgentLevel,
) -> Result<(Project, DnsZone), String> {
    let reach = agent_reaches_a_project::run(database, agent, &asked.project, needed).await?;
    let zone = zones::find_by_name(database, asked.zone.trim())
        .await
        .map_err(|error| error.to_string())?
        .filter(|zone| zone.project_id.as_deref() == Some(reach.project.id.as_str()))
        .ok_or_else(|| {
            format!(
                "Project \"{}\" has no zone \"{}\". list_zones gives the ones it has.",
                reach.project.slug, asked.zone
            )
        })?;
    if needed == AgentLevel::Control && !zone.is_ours() {
        return Err(format!(
            "Zone \"{}\" is administered from another node, and is changed there.",
            zone.name
        ));
    }
    Ok((reach.project, zone))
}
