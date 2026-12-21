use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_an_organisation;
use crate::features::agents::set_organisation_quota_request::SetOrganisationQuotaRequest;
use crate::features::organisations::node_user_set_organisation_quota;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetOrganisationQuotaRequest,
) -> Result<String, String> {
    let organisation =
        agent_finds_an_organisation::run(database, agent, &asked.organisation, AgentLevel::Control)
            .await?;
    let memory = asked.memory.as_deref().unwrap_or_default().trim();
    let cpu = asked.cpu.as_deref().unwrap_or_default().trim();
    node_user_set_organisation_quota::run(database, &agent.account, &organisation.id, memory, cpu)
        .await?;
    let or_none = |typed: &str| match typed.is_empty() {
        true => "no ceiling".to_string(),
        false => typed.to_string(),
    };
    Ok(format!(
        "Organisation \"{}\" may be promised: memory {}, CPU {}. What it already runs is not \
         stopped by a lower ceiling; the next promise is refused.",
        organisation.slug,
        or_none(memory),
        or_none(cpu)
    ))
}
