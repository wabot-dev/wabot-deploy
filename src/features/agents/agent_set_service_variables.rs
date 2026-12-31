use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::features::agents::set_service_variables_request::SetServiceVariablesRequest;
use crate::features::agents::{agent_draws_values, agent_finds_a_service};
use crate::features::services::set_service_env_command::SetServiceEnv;

/// **A value goes in and never comes out.** The agent writes what it
/// already has, or names a variable for the node to make; the answer
/// names what was set, what was made and what was removed, and says
/// nothing of what anything is now set to.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetServiceVariablesRequest,
) -> Result<DeploymentAskedResponse, String> {
    let named = ServiceNamedRequest {
        project: asked.project.clone(),
        service: asked.service.clone(),
    };
    let (project, service) =
        agent_finds_a_service::run(database, agent, &named, AgentLevel::Control).await?;
    if asked.set.is_empty() && asked.generate.is_empty() && asked.unset.is_empty() {
        return Err("Name at least one variable to set, to generate or to unset.".into());
    }
    let made = agent_draws_values::run(&asked.set, &asked.generate, &service.env)?;

    let mut env = service.env.clone();
    let mut removed = Vec::new();
    for name in &asked.unset {
        if env.remove(name.trim()).is_some() {
            removed.push(name.trim().to_string());
        }
    }
    for (name, value) in asked.set.iter().chain(&made.values) {
        env.insert(name.clone(), value.clone());
    }
    let applied = SetServiceEnv {
        service: &service,
        env: env.into_iter().collect(),
        by: Some(&agent.account.id),
        reason: "agent",
    }
    .run(database)
    .await?;

    let set: Vec<&str> = asked.set.iter().map(|(name, _)| name.as_str()).collect();
    Ok(DeploymentAskedResponse {
        service_id: applied.service.id,
        release_id: applied.release_id,
        afresh: false,
        say: format!(
            "Set on \"{}\": {}.{} Removed: {}. A deployment with the new values is queued; \
             describe_service lists the names that are set, never their values.{}{}",
            service.slug,
            match set.is_empty() {
                true => "nothing".to_string(),
                false => set.join(", "),
            },
            made.say,
            match removed.is_empty() {
                true => "nothing".to_string(),
                false => removed.join(", "),
            },
            match made.values.is_empty() {
                true => String::new(),
                false => format!(
                    " {} reads what was made at {}/projects/{}/services/{}/settings/environment.",
                    agent.account.username, agent.connection.issuer, project.slug, service.slug
                ),
            },
            made.public,
        ),
    })
}
