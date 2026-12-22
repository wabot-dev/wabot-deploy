use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::port_named_request::PortNamedRequest;
use crate::features::services::delete_service_port_command::DeleteServicePort;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::ports;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &PortNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<DeploymentAskedResponse>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    if service.kind.is_managed() {
        return Err(agent_finds_a_service::the_nodes_to_declare(
            &service,
            "its ports and names",
        ));
    }
    let port = ports::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|port| port.id == asked.port.trim())
        .ok_or_else(|| {
            format!(
                "\"{}\" has no port \"{}\". describe_service gives the ones it has, each with \
                 its id.",
                service.slug, asked.port
            )
        })?;
    let mut stops = Vec::new();
    if let Some(name) = &port.hostname {
        stops.push(format!("https://{name} stops answering"));
    }
    if let Some(number) = port.host_port {
        stops.push(format!("the node's port {number} closes"));
    }
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Remove port {} from \"{}\" of project \"{}\"? Accepting deploys the service again \
             without it{}.",
            port.container_port,
            service.slug,
            project.slug,
            match stops.is_empty() {
                true => String::new(),
                false => format!(": {}", stops.join(" and ")),
            }
        )));
    }
    DeleteServicePort {
        service: &service,
        port_id: &port.id,
    }
    .run(database)
    .await?;
    deployer.sync_routes().await;
    Ok(AgentActedResponse::Done(
        DeploymentAskedResponse::of_a_setting(
            &service,
            format!(
                "Port {} of \"{}\" is removed.",
                port.container_port, service.slug
            ),
        ),
    ))
}
