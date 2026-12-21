use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_describe_zone::described;
use crate::features::agents::agent_finds_a_zone;
use crate::features::agents::zone_described_response::ZoneDescribedResponse;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::dns::check_delegation_command::CheckDelegation;
use crate::infra::repositories::zones;

/// Asks the domain's parent what it lists, keeps the answer on the zone as
/// the console's own button does, and answers with the zone as it reads
/// now. It needs control because it writes, and because that is what the
/// button asks of a person.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ZoneNamedRequest,
) -> Result<ZoneDescribedResponse, String> {
    let (project, zone) =
        agent_finds_a_zone::run(database, agent, asked, AgentLevel::Control).await?;
    CheckDelegation { zone: &zone }
        .run(database)
        .await
        .map_err(|error| {
            tracing::warn!(%error, zone = %zone.name, "could not check the delegation");
            "What the registrar lists could not be kept. Try again.".to_string()
        })?;
    let zone = zones::find_by_name(database, zone.name.as_str())
        .await
        .map_err(|error| error.to_string())?
        .unwrap_or(zone);
    described(database, &project, &zone).await
}
