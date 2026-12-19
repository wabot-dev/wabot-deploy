use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::act_on_service_request::ActOnServiceRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::features::services::delete_service_command::DeleteService;
use crate::infra::deploy::Deployer;

/// A managed database or a store is not an agent's to delete: what goes
/// with one is its data, and the console asks for more than a yes before
/// it does that.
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
    if service.kind.is_managed() {
        return Err(format!(
            "\"{}\" is a managed {}: deleting it deletes its data, and that is done in the \
             console.",
            service.slug,
            service.kind.as_str()
        ));
    }
    if !asked.confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Delete the service \"{}\" of project \"{}\"? Accepting deletes it for good: its \
             containers, its volumes and their data, its names and its releases.",
            service.slug, project.slug
        )));
    }
    DeleteService {
        project: &project,
        service: &service,
        confirm: &service.slug,
    }
    .run(database, deployer)
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "\"{}\" is deleted.",
        service.slug
    )))
}
