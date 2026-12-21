use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_an_organisation;
use crate::features::agents::organisation_named_request::OrganisationNamedRequest;
use crate::features::organisations::node_user_delete_organisation;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::access;

/// **Never one that holds a project.** In the console deleting an
/// organisation deletes its projects with it, and an agent does not
/// reach a project it was not granted — least of all to delete it, and a
/// project closed to agents is one it cannot even be told of.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    deployer: &Deployer,
    agent: &Agent,
    asked: &OrganisationNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let organisation =
        agent_finds_an_organisation::run(database, agent, &asked.organisation, AgentLevel::Control)
            .await?;
    let held = access::of_tenant(database, &organisation.id)
        .await
        .map_err(|error| error.to_string())?
        .len();
    if held > 0 {
        return Err(format!(
            "Organisation \"{}\" holds {held} project(s), and deleting it deletes them. That is \
             done by a person in the console.",
            organisation.slug
        ));
    }
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Delete the organisation \"{}\"? It holds no project. Its console goes with it, \
             and so do the accounts of its people and the invitations into it.",
            organisation.name
        )));
    }
    node_user_delete_organisation::run(
        database,
        container,
        deployer,
        &agent.account,
        &organisation.id,
    )
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "Organisation \"{}\" is deleted.",
        organisation.slug
    )))
}
