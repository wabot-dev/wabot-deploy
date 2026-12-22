use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::redirect_named_request::RedirectNamedRequest;
use crate::features::services::delete_service_redirect_command::DeleteServiceRedirect;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::redirects;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &RedirectNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let redirect = redirects::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|redirect| redirect.hostname == asked.hostname.trim())
        .ok_or_else(|| {
            format!(
                "\"{}\" redirects no \"{}\". describe_service lists the names it redirects.",
                service.slug, asked.hostname
            )
        })?;
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Remove the redirect from {} to {}, of \"{}\" in project \"{}\"? Accepting stops \
             {} answering at once.",
            redirect.hostname, redirect.target, service.slug, project.slug, redirect.hostname
        )));
    }
    DeleteServiceRedirect {
        service: &service,
        hostname: &redirect.hostname,
    }
    .run(database)
    .await?;
    deployer.sync_routes().await;
    Ok(AgentActedResponse::Done(format!(
        "{} no longer redirects to {}.",
        redirect.hostname, redirect.target
    )))
}
