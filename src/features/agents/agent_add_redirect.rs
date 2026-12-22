use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::put_redirect_request::PutRedirectRequest;
use crate::features::services::add_service_redirect_command::AddServiceRedirect;
use crate::features::services::add_service_redirect_request::AddServiceRedirectRequest;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &PutRedirectRequest,
) -> Result<String, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let request = AddServiceRedirectRequest {
        hostname: asked.hostname.trim().to_string(),
        to: asked.to.trim().to_string(),
    };
    AddServiceRedirect {
        service: &service,
        asked: &request,
    }
    .run(database)
    .await?;
    deployer.sync_routes().await;
    deployer.tell_edges(&service).await;
    Ok(format!(
        "{} now redirects to {}, with a certificate of its own. Nothing was deployed: a \
         redirect is answered by the node, not by the service.",
        request.hostname, request.to
    ))
}
