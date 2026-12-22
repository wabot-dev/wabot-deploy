use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::move_copy_request::MoveCopyRequest;
use crate::features::agents::{agent_finds_a_candidate, agent_finds_a_service};
use crate::features::services::set_service_placement_command::{On, SetServicePlacement};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::replicas;

/// One copy to another node, asked first: it is stopped where it runs
/// and started there, and for a moment the service has one copy fewer.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &MoveCopyRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let held = replicas::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?;
    let Some(copy) = held.iter().find(|copy| copy.slot == asked.slot) else {
        return Err(format!(
            "\"{}\" has no copy #{}. describe_service numbers the ones it has.",
            service.slug, asked.slot
        ));
    };
    let (to, there) = match asked.to.trim() {
        "here" => (None, "this node".to_string()),
        named => {
            let node =
                agent_finds_a_candidate::run(database, service.kind.placement_capability(), named)
                    .await?;
            match node.is_self {
                true => (None, "this node".to_string()),
                false => (Some(node.id), node.name),
            }
        }
    };
    if to.as_deref() == copy.node_id.as_deref() {
        return Err(format!(
            "Copy #{} of \"{}\" runs on {there} already.",
            copy.slot, service.slug
        ));
    }
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Move copy #{} of \"{}\" in project \"{}\" to {there}? Accepting stops it where it \
             runs and starts it there.",
            copy.slot, service.slug, project.slug
        )));
    }
    SetServicePlacement {
        project: &project,
        service: &service,
        slots: &[(copy.slot, to.unwrap_or_default())],
        replicas: &held.len().to_string(),
        on: "",
    }
    .run(On { database, deployer })
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "Copy #{} of \"{}\" is placed on {there}. describe_service says how it started.",
        copy.slot, service.slug
    )))
}
