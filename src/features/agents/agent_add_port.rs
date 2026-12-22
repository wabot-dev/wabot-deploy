use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::add_port_request::AddPortRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::services::add_service_port_command::AddServicePort;
use crate::features::services::add_service_port_request::AddServicePortRequest;
use crate::infra::deploy::Deployer;
use crate::infra::edge::policy::{self, RenewWith};

/// **Asked first when somebody would reach it.** A name or a published
/// port on a service whose list already lets people in is open to them
/// the moment it deploys, and who may connect is a person's to say: so
/// the person says it here. On a service closed to everybody nothing is
/// asked, because nothing is reached until somebody opens its list.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &AddPortRequest,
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
    let hostname = asked.hostname.as_deref().unwrap_or_default().trim();
    let publish = asked.publish.unwrap_or(false);
    let signed_here = asked.signed_here.unwrap_or(false);
    let request = AddServicePortRequest {
        container_port: u16::try_from(asked.container_port)
            .map_err(|_| "A port is a number between 1 and 65535.".to_string())?,
        publish,
        hostname: hostname.to_string(),
        https: !hostname.is_empty(),
        without_authority: signed_here,
    };
    let reached = agent_finds_a_service::let_in(database, &service)
        .await?
        .filter(|_| publish || !hostname.is_empty());
    if let (Some(who), false) = (&reached, confirmed) {
        return Ok(AgentActedResponse::Ask(format!(
            "Open port {} of \"{}\" in project \"{}\"{}{}? Its list already lets in {who}, so \
             accepting makes it reachable by them as soon as it is deployed.",
            request.container_port,
            service.slug,
            project.slug,
            match hostname.is_empty() {
                true => String::new(),
                false => format!(", answering at https://{hostname}"),
            },
            match publish {
                true => ", published on a port of the node",
                false => "",
            }
        )));
    }

    let port = AddServicePort {
        service: &service,
        asked: &request,
    }
    .run(database)
    .await?;
    deployer.tell_edges(&service).await;
    if let (Some(name), true) = (port.hostname.as_deref(), signed_here) {
        if let Err(error) = policy::store_source(database, name, &RenewWith::SelfSigned).await {
            tracing::error!(%error, "could not store the certificate source");
        }
    }

    let mut said = format!(
        "Port {} of \"{}\" is declared",
        port.container_port, service.slug
    );
    if let Some(name) = &port.hostname {
        said.push_str(&format!(", answering at https://{name}"));
    }
    if let Some(number) = port.host_port {
        said.push_str(&format!(", published on the node's port {number}"));
    }
    said.push('.');
    if reached.is_none() && port.reached_from_elsewhere() {
        said.push_str(&format!(
            " Its list lets nobody in: who may connect is set by a person, at \
             {}/projects/{}/services/{}/settings/access.",
            agent.connection.issuer, project.slug, service.slug
        ));
    }
    Ok(AgentActedResponse::Done(
        DeploymentAskedResponse::of_a_setting(&service, said),
    ))
}
