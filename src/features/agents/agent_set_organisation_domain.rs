use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_an_organisation;
use crate::features::agents::set_organisation_domain_request::SetOrganisationDomainRequest;
use crate::features::organisations::node_user_set_organisation_domain;
use crate::infra::deploy::Deployer;

/// Always asked: the name is where the organisation's console answers,
/// what its service names hang off, and where its people's passkeys and
/// agents were made.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetOrganisationDomainRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let organisation =
        agent_finds_an_organisation::run(database, agent, &asked.organisation, AgentLevel::Control)
            .await?;
    let wanted = asked.domain.trim();
    let none_or = |name: &str| match name.is_empty() {
        true => "none".to_string(),
        false => name.to_string(),
    };
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Change the name of organisation \"{}\" from {} to {}? Its console and every \
             service name under it move with it, for every one of its projects. Passkeys and \
             agents its people made at the old name do not work at the new one.",
            organisation.name,
            none_or(organisation.domain.as_deref().unwrap_or_default()),
            none_or(wanted)
        )));
    }
    node_user_set_organisation_domain::run(
        database,
        deployer,
        &agent.account,
        &organisation.id,
        wanted,
    )
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "Organisation \"{}\" answers at {}.",
        organisation.slug,
        none_or(wanted)
    )))
}
