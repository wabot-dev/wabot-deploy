use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_an_organisation;
use crate::features::agents::set_organisation_list_request::SetOrganisationListRequest;
use crate::features::organisations::node_user_set_organisation_allowlist;
use crate::features::organisations::set_organisation_allowlist_request::SetOrganisationAllowlistRequest;
use crate::infra::deploy::Deployer;

/// Always asked: an empty list shuts an organisation out of its own
/// console, and nothing here checks that it does not.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetOrganisationListRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let organisation =
        agent_finds_an_organisation::run(database, agent, &asked.organisation, AgentLevel::Control)
            .await?;
    let allowlist = Allowlist::parse(&asked.allowlist.join("\n"))?;
    let shown = match asked.allowlist.is_empty() {
        true => "nobody".to_string(),
        false => asked.allowlist.join(", "),
    };
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Replace who may reach the console of organisation \"{}\" with: {shown}? It \
             applies at once, and whoever is outside the list is shut out of it.",
            organisation.name
        )));
    }
    let request = SetOrganisationAllowlistRequest {
        organisation: organisation.id.clone(),
        allowlist,
    };
    node_user_set_organisation_allowlist::run(database, deployer, &agent.account, &request).await?;
    Ok(AgentActedResponse::Done(format!(
        "Who may reach the console of organisation \"{}\" now: {shown}.",
        organisation.slug
    )))
}
