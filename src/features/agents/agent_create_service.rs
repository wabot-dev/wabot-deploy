use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::entities::service::Ceilings;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::domain::values::capability::Capability;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::make_service_request::MakeServiceRequest;
use crate::features::agents::{agent_finds_a_candidate, agent_reaches_a_project};
use crate::features::services::create_service_request::CreateServiceRequest;
use crate::features::services::{node_user_create_service, tenant_user_create_service};
use crate::infra::deploy::Deployer;

/// **Made by its person, through it.** Once the agent is known to hold
/// control, the service is made by the use case its person's own console
/// calls, so every check that stands in front of them stands in front of
/// it: the quota, the room on the node, the name.
///
/// Born as the form would make one that was told only where: the
/// smallest ceilings, and **open to nobody**. Who may connect to it is
/// somebody's decision, made in the console.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &MakeServiceRequest,
) -> Result<DeploymentAskedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let image = asked.image.as_deref().unwrap_or_default().trim();
    let (on, there) = match asked.on.as_deref().map(str::trim) {
        None | Some("") => (String::new(), "this node".to_string()),
        Some(named) => {
            let node = agent_finds_a_candidate::run(database, Capability::Host, named).await?;
            match node.is_self {
                true => (String::new(), "this node".to_string()),
                false => (node.id, node.name),
            }
        }
    };
    let request = CreateServiceRequest {
        project: reach.project.slug.clone(),
        name: asked.name.trim().to_string(),
        image: image.to_string(),
        env: String::new(),
        on,
        ceilings: Ceilings::default(),
        allowlist: Allowlist::default(),
    };
    let made = match node_user::belongs_here(&agent.account) {
        true => {
            node_user_create_service::run(database, deployer, &agent.account, &request, &[]).await
        }
        false => {
            tenant_user_create_service::run(database, deployer, &agent.account, &request, &[]).await
        }
    }?;
    Ok(DeploymentAskedResponse {
        say: format!(
            "Service \"{}\" is made in project \"{}\", on {there}, with the smallest ceilings \
             and closed to everybody. add_port gives it ports and names; who may connect to them is set by a \
             person, at {}/projects/{}/services/{}/settings/access. {}",
            made.service_slug,
            made.project_slug,
            agent.connection.issuer,
            made.project_slug,
            made.service_slug,
            match image.is_empty() {
                true => "It has no image yet, so nothing is deployed.",
                false => "Its first deployment is queued.",
            }
        ),
        service_id: match image.is_empty() {
            true => String::new(),
            false => made.service_id,
        },
        release_id: None,
        afresh: false,
    })
}
