//! The service an agent named, in a project it holds enough on.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::infra::repositories::services;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ServiceNamedRequest,
    needed: AgentLevel,
) -> Result<(Project, Service), String> {
    let reach = agent_reaches_a_project::run(database, agent, &asked.project, needed).await?;
    let service = services::in_project(database, &reach.project.id, asked.service.trim())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            format!(
                "Project \"{}\" has no service \"{}\". list_services gives the ones it has.",
                reach.project.slug, asked.service
            )
        })?;
    // The same refusal the console's own forms give: what arrived on an
    // errand is changed from the node that sent it.
    if needed == AgentLevel::Control && !service.is_ours() {
        return Err(format!(
            "Service \"{}\" is administered from another node, and is changed there.",
            service.slug
        ));
    }
    Ok((reach.project, service))
}
