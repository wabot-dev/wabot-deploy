use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::zone_held_request::ZoneHeldRequest;
use crate::features::dns::node_user_evict_zone;
use crate::infra::repositories::zones;

/// Only a zone no project here holds. A project's is deleted through its
/// project, by whoever holds control there, and reads here as one that
/// does not exist — which is also what a zone of a closed project reads
/// as.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &ZoneHeldRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let zone = zones::find_by_name(database, asked.zone.trim())
        .await
        .map_err(|error| error.to_string())?
        .filter(|zone| zone.project_id.is_none())
        .ok_or_else(|| {
            format!(
                "This node holds no zone \"{}\" outside a project. describe_node_dns lists the \
                 ones it does.",
                asked.zone
            )
        })?;
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Put down the zone \"{}\"? This node stops answering for it and forgets its \
             records. If another node sent it, that node is not told to stop sending it.",
            zone.name
        )));
    }
    node_user_evict_zone::run(database, container, &agent.account, zone.name.as_str()).await?;
    Ok(AgentActedResponse::Done(format!(
        "Zone \"{}\" is put down: this node no longer answers for it.",
        zone.name
    )))
}
