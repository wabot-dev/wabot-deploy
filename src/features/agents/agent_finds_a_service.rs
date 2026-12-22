//! The service an agent named, in a project it holds enough on.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Door;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::infra::repositories::{allowlists, services};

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

/// The service an agent is about to change, by the two names it gave.
pub async fn to_change(
    database: &SqliteDatabase,
    agent: &Agent,
    project: &str,
    service: &str,
) -> Result<(Project, Service), String> {
    let named = ServiceNamedRequest {
        project: project.to_string(),
        service: service.to_string(),
    };
    run(database, agent, &named, AgentLevel::Control).await
}

/// Whom a service's list lets in, in words; `None` is nobody.
///
/// **Who may connect is never an agent's to say**, so what an agent adds
/// to a service is reached by whoever a person already let in and by
/// nobody else. This is what a question says before a name or a port is
/// added to a service that is open.
pub async fn let_in(
    database: &SqliteDatabase,
    service: &Service,
) -> Result<Option<String>, String> {
    let admitted = allowlists::admitted(database, &Door::Service(service.id.clone()))
        .await
        .map_err(|error| error.to_string())?;
    Ok(match (admitted.is_empty(), admitted.is_everyone()) {
        (true, _) => None,
        (false, true) => Some("everybody".to_string()),
        (false, false) => Some(
            admitted
                .entries()
                .iter()
                .map(|entry| entry.address())
                .collect::<Vec<_>>()
                .join(", "),
        ),
    })
}

/// What a tool that is not a managed service's says of one.
pub fn the_nodes_to_declare(service: &Service, what: &str) -> String {
    format!(
        "\"{}\" is a managed {}: {what} are the node's to declare, and are not changed.",
        service.slug,
        service.kind.as_str()
    )
}
