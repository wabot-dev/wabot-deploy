use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::hostname::Hostname;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_database;
use crate::features::agents::name_database_request::NameDatabaseRequest;
use crate::features::databases::name_database_command::NameDatabase;
use crate::infra::deploy::Deployer;
use crate::infra::edge::policy;

/// **Replacing a name asks first**: clients connect by the name its
/// certificate carries, and the old one stops being on it. What the
/// console does after the form is done here too: the certificate's
/// source follows the name, and the certificate is issued again.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &NameDatabaseRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_database::run(database, agent, &asked.project, &asked.service).await?;
    let typed = Hostname::parse(asked.hostname.trim()).as_str().to_string();
    let held = crate::infra::deploy::certificate_names(database, &project, &service)
        .await
        .into_iter()
        .next();
    if held.as_deref() == Some(typed.as_str()) {
        return Ok(AgentActedResponse::Done(format!(
            "\"{}\" answers at {typed} already.",
            service.slug
        )));
    }
    if let (Some(was), false) = (&held, confirmed) {
        return Ok(AgentActedResponse::Ask(format!(
            "Have the database \"{}\" of project \"{}\" answer at {typed} instead of {was}? \
             Accepting reissues its certificate for the new name: a client that connects as \
             {was} and checks the name is refused.",
            service.slug, project.slug
        )));
    }
    let named = NameDatabase {
        project: &project,
        service: &service,
        typed: &typed,
    }
    .run(database)
    .await?;
    if let Some(was) = &named.was {
        let source = policy::for_name(database, was).await.renew_with;
        policy::store_source(database, &named.now, &source).await?;
        if let Err(error) = policy::clear(database, was).await {
            tracing::warn!(%was, %error, "could not forget the old name's certificate source");
        }
    }
    if let Err(error) = deployer.refresh_certificates().await {
        tracing::warn!(%error, "could not reissue after the rename");
    }
    deployer.sync_routes().await;
    Ok(AgentActedResponse::Done(format!(
        "\"{}\" answers at {} now, and its certificate is being issued for it.",
        service.slug, named.now
    )))
}
