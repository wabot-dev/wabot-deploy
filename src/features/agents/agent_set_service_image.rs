use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::features::agents::set_service_image_request::SetServiceImageRequest;
use crate::features::services::set_service_image_command::SetServiceImage;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetServiceImageRequest,
) -> Result<DeploymentAskedResponse, String> {
    let named = ServiceNamedRequest {
        project: asked.project.clone(),
        service: asked.service.clone(),
    };
    let (_, service) =
        agent_finds_a_service::run(database, agent, &named, AgentLevel::Control).await?;
    SetServiceImage {
        service: &service,
        image: asked.image.trim(),
    }
    .run(database)
    .await?;
    Ok(DeploymentAskedResponse {
        say: format!(
            "\"{}\" now names the image {}. A deployment of it is queued; describe_service says \
             how it went.",
            service.slug,
            asked.image.trim()
        ),
        service_id: service.id,
        release_id: None,
        afresh: false,
    })
}
