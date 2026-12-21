use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::make_project_request::MakeProjectRequest;
use crate::features::projects::node_user_create_project;

/// **Born closed to agents, like every project**, so making one gives
/// the agent that made it nothing in it: an owner opens it in the
/// console, and then it is asked for like any other.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &MakeProjectRequest,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let made = node_user_create_project::run(database, &agent.account, asked.name.trim()).await?;
    Ok(format!(
        "Project \"{}\" is made, as \"{}\". It is closed to agents, as every project is born: \
         one of its owners opens it in the console, at {}/projects/{}/settings/agents, and \
         then you ask for it with request_access.",
        made.name, made.slug, agent.connection.issuer, made.slug
    ))
}
