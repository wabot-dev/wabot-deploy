use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::make_organisation_request::MakeOrganisationRequest;
use crate::features::organisations::node_user_create_organisation;

/// Made empty: nobody is in it and it has no console until it has a
/// name. Who its first owner is is a way in, and is somebody's to give
/// in the console.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &MakeOrganisationRequest,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let made =
        node_user_create_organisation::run(database, &agent.account, asked.name.trim()).await?;
    Ok(format!(
        "Organisation \"{}\" is made, as \"{}\". It has no ceilings, no console of its own and \
         nobody in it: its first owner is invited by a person in the console, at \
         {}/organisations/{}.",
        made.name, made.slug, agent.connection.issuer, made.slug
    ))
}
