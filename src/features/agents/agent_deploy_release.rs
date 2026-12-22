use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::release_named_request::ReleaseNamedRequest;
use crate::features::services::choose_release_command::ChooseRelease;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ReleaseNamedRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let release = ChooseRelease {
        service: &service,
        release_id: asked.release.trim(),
    }
    .run(database)
    .await
    .map_err(|reason| {
        format!(
            "{reason}: describe_service lists the releases of \"{}\".",
            service.slug
        )
    })?;
    Ok(DeploymentAskedResponse {
        say: format!(
            "A deployment of \"{}\" at the release {} ({}) is queued; describe_service says \
             how it went.",
            service.slug, release.id, release.reference
        ),
        service_id: service.id,
        release_id: Some(release.id),
        afresh: false,
    })
}
