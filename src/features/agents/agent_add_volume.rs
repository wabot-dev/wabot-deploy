use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::add_volume_request::AddVolumeRequest;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::services::add_service_volume_command::AddServiceVolume;
use crate::features::services::add_service_volume_request::AddServiceVolumeRequest;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &AddVolumeRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let request = AddServiceVolumeRequest {
        path: asked.path.trim().to_string(),
        name: asked.name.as_deref().unwrap_or_default().trim().to_string(),
    };
    let volume = AddServiceVolume {
        service: &service,
        asked: &request,
    }
    .run(database)
    .await?;
    Ok(DeploymentAskedResponse::of_a_setting(
        &service,
        format!(
            "\"{}\" keeps {} between deployments, as the volume \"{}\": a directory on the \
             node each copy runs on, empty to begin with.",
            service.slug, volume.path, volume.name
        ),
    ))
}
