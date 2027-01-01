use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::connection_named_request::ConnectionNamedRequest;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::services::connect_service_command::{ConnectService, Target};
use crate::features::services::connect_service_request::ConnectServiceRequest;
use crate::features::services::{node_user_disconnect_service, tenant_user_disconnect_service};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::connections;

/// A connection taken away, and its credential with it. **Asked first**:
/// the database drops the user and the store the key at once, so what
/// the service is running stops reaching them before any deployment.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &ConnectionNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<DeploymentAskedResponse>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let target = ConnectService {
        project: &project,
        service: &service,
        asked: &ConnectServiceRequest {
            to: asked.from.clone(),
            bucket: asked.bucket.clone(),
            ..Default::default()
        },
    }
    .target(database)
    .await?;
    let (held, bucket_id, what) = match &target {
        Target::Database(held) => (held, None, format!("the database \"{}\"", held.slug)),
        Target::Bucket(held, bucket) => (
            held,
            Some(bucket.id.clone()),
            format!("the bucket \"{}\" of \"{}\"", bucket.name, held.slug),
        ),
    };
    let Some(connection) = connections::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|connection| connection.target_id == held.id && connection.bucket_id == bucket_id)
    else {
        return Err(format!(
            "\"{}\" holds no connection to {what}. describe_service lists the ones it has.",
            service.slug
        ));
    };
    let names: Vec<&str> = connection
        .variables
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Take from \"{}\" its connection to {what} in project \"{}\"? Its credential there \
             is deleted at once, so what \"{}\" is running stops reaching it now, and {} {} \
             unset at its next deployment.",
            service.slug,
            project.slug,
            service.slug,
            names.join(", "),
            match names.len() {
                1 => "is",
                _ => "are",
            }
        )));
    }
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_disconnect_service::run(
                database,
                deployer,
                &agent.account,
                &service,
                &connection,
            )
            .await
        }
        false => {
            tenant_user_disconnect_service::run(
                database,
                deployer,
                &agent.account,
                &service,
                &connection,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(
        DeploymentAskedResponse::of_a_setting(
            &service,
            format!(
                "\"{}\" no longer holds a connection to {what}, and its credential there is \
                 deleted. {} no longer set by it.",
                service.slug,
                match names.len() {
                    1 => format!("{} is", names[0]),
                    _ => format!("{} are", names.join(", ")),
                }
            ),
        ),
    ))
}
