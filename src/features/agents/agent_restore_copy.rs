use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::restore_copy_request::RestoreCopyRequest;
use crate::features::agents::{agent_describe_database, agent_finds_a_service};
use crate::features::buckets::restore_store_command::RestoreStore;
use crate::features::buckets::restore_store_request::RestoreStoreRequest;
use crate::features::databases::restore_database_command::RestoreDatabase;
use crate::infra::config::Config;
use crate::infra::deploy::Deployer;

/// **Into a copy, never over the original**, so nothing is asked: the
/// original goes on serving and the copy is a new service beside it,
/// which the quota and the node's room have to admit like any other.
///
/// The answer says when the backup was taken and not where it is kept:
/// that is a path on the node's disk, or a bucket of its operator's.
pub async fn run(
    database: &Arc<SqliteDatabase>,
    config: &Config,
    deployer: &Deployer,
    agent: &Agent,
    asked: &RestoreCopyRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let at = asked.at.as_deref().unwrap_or_default().trim();
    let into = asked.into.as_deref().unwrap_or_default().trim();
    if service.kind.is_store() {
        let request = RestoreStoreRequest {
            project: project.slug.clone(),
            store: service.slug.clone(),
            at: at.to_string(),
            into: into.to_string(),
            hostname: asked
                .hostname
                .as_deref()
                .unwrap_or_default()
                .trim()
                .to_string(),
        };
        let restored = RestoreStore {
            project: &project,
            service: &service,
            asked: &request,
        }
        .run(database, config, deployer)
        .await?;
        deployer.sync_routes().await;
        return Ok(DeploymentAskedResponse {
            say: format!(
                "\"{}\" is made beside \"{}\", from the backup taken at {} UTC; its first \
                 deployment is queued and brings its objects back. It lets in whoever the \
                 original does, and has no key yet: a person makes one in the console.",
                restored.service.slug,
                service.slug,
                agent_describe_database::moment(restored.taken_at)
            ),
            service_id: restored.service.id,
            release_id: None,
            afresh: false,
        });
    }
    if !service.kind.is_database() {
        return Err(format!(
            "\"{}\" is neither a managed database nor a store: a plain service's volumes are \
             in the node's own backups, and are restored on the machine.",
            service.slug
        ));
    }
    let restored = RestoreDatabase {
        service: &service,
        at,
        into,
    }
    .run(database, config, deployer)
    .await?;
    Ok(DeploymentAskedResponse {
        say: format!(
            "\"{}\" is made beside \"{}\", from the backup taken at {} UTC{}; its first \
             deployment is queued. It has the original's user and password and lets in \
             whoever the original does, and it is not published.",
            restored.slug,
            service.slug,
            agent_describe_database::moment(restored.taken_at),
            match &restored.target {
                Some(moment) => format!(", replayed to {moment} UTC"),
                None => String::new(),
            }
        ),
        service_id: restored.service_id,
        release_id: None,
        afresh: false,
    })
}
