use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::make_zone_request::MakeZoneRequest;
use crate::features::agents::zone_changed_response::ZoneChangedResponse;
use crate::features::dns::create_zone_request::CreateZoneRequest;
use crate::features::dns::{node_user_create_zone, tenant_user_create_zone};

/// **Made by its person, through it**, as a service is: the use case
/// their own console calls, so a domain that overlaps another project's,
/// or holds the node's own name, is refused the agent as it is them.
///
/// Which nodes answer for it is not asked: the first ones are the ones a
/// person's zone gets, and choosing others is the operator's.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &MakeZoneRequest,
) -> Result<ZoneChangedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let request = CreateZoneRequest {
        project: reach.project.slug.clone(),
        name: asked.name.trim().to_string(),
    };
    let made = match node_user::belongs_here(&agent.account) {
        true => node_user_create_zone::run(database, container, &agent.account, &request).await,
        false => tenant_user_create_zone::run(database, container, &agent.account, &request).await,
    }?;
    Ok(ZoneChangedResponse {
        say: format!(
            "Zone \"{}\" is made in project \"{}\". Nobody asks these name servers about it \
             until the domain's registrar lists them: describe_zone gives their names, and \
             check_delegation asks the registrar's side what it lists.",
            made.name, reach.project.slug
        ),
        zone: made.name,
    })
}
