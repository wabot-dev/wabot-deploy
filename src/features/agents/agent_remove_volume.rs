use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::volume_named_request::VolumeNamedRequest;
use crate::features::services::delete_service_volume_command::DeleteServiceVolume;
use crate::infra::repositories::volumes;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &VolumeNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<DeploymentAskedResponse>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    if service.kind.is_managed() {
        return Err(agent_finds_a_service::the_nodes_to_declare(
            &service,
            "its volumes",
        ));
    }
    let volume = volumes::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|volume| volume.id == asked.volume.trim())
        .ok_or_else(|| {
            format!(
                "\"{}\" has no volume \"{}\". describe_service gives the ones it has, each \
                 with its id.",
                service.slug, asked.volume
            )
        })?;
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Take the volume \"{}\" ({}) off \"{}\" of project \"{}\"? Accepting deploys the \
             service again without it, so it stops seeing what it wrote there. The files stay \
             on the node's disk until the service is deleted.",
            volume.name, volume.path, service.slug, project.slug
        )));
    }
    DeleteServiceVolume {
        service: &service,
        volume_id: &volume.id,
    }
    .run(database)
    .await?;
    Ok(AgentActedResponse::Done(
        DeploymentAskedResponse::of_a_setting(
            &service,
            format!("\"{}\" no longer keeps {}.", service.slug, volume.path),
        ),
    ))
}
