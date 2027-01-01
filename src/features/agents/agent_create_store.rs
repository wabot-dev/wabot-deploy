use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::policies::presets;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::domain::values::capability::Capability;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::make_store_request::MakeStoreRequest;
use crate::features::agents::{agent_finds_a_candidate, agent_reaches_a_project};
use crate::features::buckets::create_store_request::CreateStoreRequest;
use crate::features::buckets::{node_user_create_store, tenant_user_create_store};
use crate::infra::deploy::Deployer;

/// Made by its person, through it, and born **closed to everybody**:
/// opening it is `set_service_allowlist`. A key to it is a way in, so
/// there is none until a person makes one.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &MakeStoreRequest,
) -> Result<DeploymentAskedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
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
    let request = CreateStoreRequest {
        project: reach.project.slug.clone(),
        name: asked.name.trim().to_string(),
        hostname: asked
            .hostname
            .as_deref()
            .unwrap_or_default()
            .trim()
            .to_string(),
        memory: match &asked.memory {
            Some(typed) => presets::parse_bytes(typed)?
                .map(|bytes| bytes.to_string())
                .unwrap_or_default(),
            None => String::new(),
        },
        disk: asked.disk.trim().to_string(),
        on,
        allowlist: Allowlist::default(),
    };
    let (project, service) = match node_user::belongs_here(&agent.account) {
        true => node_user_create_store::run(database, deployer, &agent.account, &request).await,
        false => tenant_user_create_store::run(database, deployer, &agent.account, &request).await,
    }?;
    deployer.sync_routes().await;
    Ok(DeploymentAskedResponse {
        say: format!(
            "The store \"{}\" is made in project \"{}\", closed to everybody; its first \
             deployment is queued. create_bucket makes its buckets, and set_service_allowlist \
             says who may connect to it. connect_service gives a service of the project a \
             key of its own to a bucket; any other key is made by a person, at \
             {}/projects/{}/services/{}/buckets.",
            service.slug, project.slug, agent.connection.issuer, project.slug, service.slug
        ),
        service_id: service.id,
        release_id: None,
        afresh: false,
    })
}
