use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::act_on_service_request::ActOnServiceRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::features::services::stop_service_command::StopService;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &ActOnServiceRequest,
) -> Result<AgentActedResponse<String>, String> {
    let named = ServiceNamedRequest {
        project: asked.project.clone(),
        service: asked.service.clone(),
    };
    let (project, service) =
        agent_finds_a_service::run(database, agent, &named, AgentLevel::Control).await?;
    if !asked.confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Stop the service \"{}\" of project \"{}\"? Accepting stops every copy of it; \
             whatever it serves stops answering until it is deployed again.",
            service.slug, project.slug
        )));
    }
    StopService {
        project: &project,
        service: &service,
    }
    .run(deployer)
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "\"{}\" is stopped. deploy_service starts it again.",
        service.slug
    )))
}
