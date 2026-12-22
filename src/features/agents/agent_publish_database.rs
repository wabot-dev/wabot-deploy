use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::publish_database_request::PublishDatabaseRequest;
use crate::features::agents::{agent_finds_a_database, agent_finds_a_service};
use crate::features::databases::publish_database_command::PublishDatabase;
use crate::infra::repositories::ports;

/// **Asked first whenever somebody is on the other side.** Publishing a
/// database whose list already lets people in opens it to them, and
/// taking a published one back cuts off whoever connects from outside.
/// Published with a list that lets nobody in, it reaches nobody until a
/// person opens that list.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &PublishDatabaseRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<DeploymentAskedResponse>, String> {
    let (project, service) =
        agent_finds_a_database::run(database, agent, &asked.project, &asked.service).await?;
    let number = || async {
        ports::of_service(database, &service.id)
            .await
            .map(|held| held.into_iter().next().and_then(|port| port.host_port))
            .map_err(|error| error.to_string())
    };
    let published = number().await?;
    if asked.published == published.is_some() {
        return Err(match published {
            Some(port) => format!(
                "\"{}\" is published already, on the node's port {port}.",
                service.slug
            ),
            None => format!("\"{}\" is not published.", service.slug),
        });
    }
    let reached = agent_finds_a_service::let_in(database, &service).await?;
    if !confirmed {
        match (asked.published, &reached, published) {
            (true, Some(who), _) => {
                return Ok(AgentActedResponse::Ask(format!(
                    "Publish the database \"{}\" of project \"{}\" on a port of the node? Its \
                     list already lets in {who}, so accepting makes it reachable by them as \
                     soon as it is deployed.",
                    service.slug, project.slug
                )))
            }
            (false, _, Some(port)) => {
                return Ok(AgentActedResponse::Ask(format!(
                    "Take the database \"{}\" of project \"{}\" off the node's port {port}? \
                     Accepting deploys it again without it: whoever connects from outside the \
                     project loses it.",
                    service.slug, project.slug
                )))
            }
            _ => {}
        }
    }
    PublishDatabase {
        service: &service,
        published: asked.published,
    }
    .run(database)
    .await?;
    let said = match (asked.published, number().await?, reached) {
        (true, Some(port), Some(who)) => format!(
            "\"{}\" is published on the node's port {port}, for {who}.",
            service.slug
        ),
        (true, Some(port), None) => format!(
            "\"{}\" is published on the node's port {port}. Its list lets nobody in: who may \
             connect is set by a person, at {}/projects/{}/services/{}/settings/access.",
            service.slug, agent.connection.issuer, project.slug, service.slug
        ),
        (true, None, _) => format!("\"{}\" is published.", service.slug),
        (false, ..) => format!("\"{}\" is no longer published.", service.slug),
    };
    Ok(AgentActedResponse::Done(
        DeploymentAskedResponse::of_a_setting(&service, said),
    ))
}
