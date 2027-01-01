use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::entities::database_user::Access;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::make_connection_request::MakeConnectionRequest;
use crate::features::services::connect_service_command::{ConnectService, Target};
use crate::features::services::connect_service_request::ConnectServiceRequest;
use crate::features::services::{node_user_connect_service, tenant_user_connect_service};
use crate::infra::deploy::{Deployer, UsersWritten};

/// A service given a database or a bucket of its own project, without
/// the agent holding what opens it. Asked for by Jorge on 2026-12-31:
/// until then a service reached a database only by a string a person
/// copied out of the console, and that string was the administrator's.
///
/// **Always asked first**, saying which service is given what and what
/// it may do there. The agent never sees the credential, and it has just
/// put one in a container whose command it can change: its person is
/// the one who decides that is all right.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &MakeConnectionRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<DeploymentAskedResponse>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let request = ConnectServiceRequest {
        to: asked.to.clone(),
        bucket: asked.bucket.clone(),
        access: asked.access.clone(),
        variables: asked.variables.clone(),
    };
    let checked = ConnectService {
        project: &project,
        service: &service,
        asked: &request,
    }
    .checked(database)
    .await?;
    let (what, may): (String, &str) = match &checked.target {
        Target::Database(held) => (
            format!("the database \"{}\"", held.slug),
            Access::parse(&asked.access)
                .map_or("reading every table and changing nothing", Access::in_words),
        ),
        Target::Bucket(held, bucket) => (
            format!("the bucket \"{}\" of \"{}\"", bucket.name, held.slug),
            match asked.access.trim() {
                "write" => "reading and writing what it holds",
                _ => "reading what it holds",
            },
        ),
    };
    let variables = &checked.variables;
    let named: Vec<String> = variables
        .iter()
        .map(|(name, field)| format!("{name} ({})", field.as_str()))
        .collect();
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "{} \"{}\" a connection to {what} in project \"{}\"? The node {} a credential \
             for it alone, good for {may}, and sets {} on \"{}\" when it is next deployed. \
             Nobody is shown the secret. \"{}\" holds it from then on, and so does whoever \
             decides what \"{}\" runs.",
            match checked.had {
                Some(_) => "Change for",
                None => "Give",
            },
            service.slug,
            project.slug,
            match checked.had {
                Some(_) => "keeps",
                None => "makes",
            },
            named.join(", "),
            service.slug,
            service.slug,
            service.slug
        )));
    }
    let made = match node_user::belongs_here(&agent.account) {
        true => {
            node_user_connect_service::run(
                database,
                deployer,
                &agent.account,
                &project,
                &service,
                &request,
            )
            .await
        }
        false => {
            tenant_user_connect_service::run(
                database,
                deployer,
                &agent.account,
                &project,
                &service,
                &request,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(
        DeploymentAskedResponse::of_a_setting(
            &service,
            format!(
                "\"{}\" {} {what} as \"{}\", good for {may}. It sets {}, and no value is in any \
                 answer.{}",
                service.slug,
                match made.changed {
                    true => "keeps its connection to",
                    false => "is connected to",
                },
                made.credential,
                named.join(", "),
                match made.written {
                    Some(UsersWritten::Now) => " The database has the user now.",
                    Some(UsersWritten::Told) =>
                        " The node running the database's primary was told to make the user.",
                    Some(UsersWritten::AtItsNextStart) =>
                        " The database is not running, and makes the user when it starts.",
                    None => "",
                }
            ),
        ),
    ))
}
