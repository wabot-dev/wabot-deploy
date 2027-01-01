use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::entities::database::Engine;
use crate::domain::policies::presets;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::domain::values::capability::Capability;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::make_database_request::MakeDatabaseRequest;
use crate::features::agents::{agent_finds_a_candidate, agent_reaches_a_project};
use crate::features::databases::create_database_request::CreateDatabaseRequest;
use crate::features::databases::{node_user_create_database, tenant_user_create_database};
use crate::infra::deploy::Deployer;

/// **Made by its person, through it**, as a service is: the use case
/// their own console calls, so the engine's floor, the quota and the
/// room on the node stand in front of it too. Born **closed to
/// everybody and not published**, with the node's own image.
///
/// Its address, user and password are in no answer: a person reads them
/// in the console, and gives them to a service there or through
/// `secret_form`.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &MakeDatabaseRequest,
) -> Result<DeploymentAskedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let engine = Engine::parse(&asked.engine);
    let on = match asked.on.as_deref().map(str::trim) {
        None | Some("") => String::new(),
        Some(named) => {
            let node = agent_finds_a_candidate::run(database, Capability::Store, named).await?;
            match node.is_self {
                true => String::new(),
                false => node.id,
            }
        }
    };
    let request = CreateDatabaseRequest {
        project: reach.project.slug.clone(),
        name: asked.name.trim().to_string(),
        engine: asked.engine.clone(),
        version: asked
            .version
            .as_deref()
            .map(str::trim)
            .unwrap_or(engine.default_version())
            .to_string(),
        memory: match &asked.memory {
            Some(typed) => presets::parse_bytes(typed)?
                .map(|bytes| bytes.to_string())
                .unwrap_or_default(),
            None => String::new(),
        },
        mode: asked.mode.clone().unwrap_or_default(),
        image: None,
        on,
        allowlist: Allowlist::default(),
    };
    let (project, service) = match node_user::belongs_here(&agent.account) {
        true => node_user_create_database::run(database, deployer, &agent.account, &request).await,
        false => {
            tenant_user_create_database::run(database, deployer, &agent.account, &request).await
        }
    }?;
    Ok(DeploymentAskedResponse {
        say: format!(
            "The {} database \"{}\" is made in project \"{}\", closed to everybody and not \
             published; its first deployment is queued. set_service_allowlist says who may \
             connect to it. Its address, user and password are in no answer here: a person \
             reads them at {}/projects/{}/services/{}. connect_service gives a service \
             of the project a user of its own on it, with nobody reading anything.",
            engine.label(),
            service.slug,
            project.slug,
            agent.connection.issuer,
            project.slug,
            service.slug
        ),
        service_id: service.id,
        release_id: None,
        afresh: false,
    })
}
