use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::service_named_request::ServiceNamedRequest;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ServiceNamedRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (_, service) =
        agent_finds_a_service::run(database, agent, asked, AgentLevel::Control).await?;
    Ok(DeploymentAskedResponse {
        say: format!(
            "A deployment of \"{}\" is queued. It runs after this answer: describe_service says \
             how it went.",
            service.slug
        ),
        service_id: service.id,
        release_id: None,
        afresh: true,
    })
}
