use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::group_changed_response::GroupChangedResponse;
use crate::features::agents::set_group_variables_request::SetGroupVariablesRequest;
use crate::features::agents::{agent_draws_values, agent_reaches_a_project};
use crate::features::projects::set_env_group_command::SetEnvGroup;
use crate::infra::repositories::{env_groups, services};

/// **A value goes in and never comes out.** What the group held is kept
/// except for what was named, and every running service that takes it is
/// deployed again, as the console's form does.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetGroupVariablesRequest,
) -> Result<GroupChangedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let project = reach.project;
    if asked.set.is_empty() && asked.generate.is_empty() && asked.unset.is_empty() {
        return Err("Name at least one variable to set, to generate or to unset.".into());
    }
    let Some(group) = env_groups::find(database, &project.id, asked.group.trim())
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err(format!(
            "Project \"{}\" has no shared group \"{}\". describe_project lists the ones it has.",
            project.slug, asked.group
        ));
    };
    let made = agent_draws_values::run(&asked.set, &asked.generate, &group.env)?;
    let mut env = group.env.clone();
    let mut removed = Vec::new();
    for name in &asked.unset {
        if env.remove(name.trim()).is_some() {
            removed.push(name.trim().to_string());
        }
    }
    for (name, value) in asked.set.iter().chain(&made.values) {
        env.insert(name.clone(), value.clone());
    }
    let saved = SetEnvGroup {
        project: &project,
        name: &group.name,
        env: &env,
    }
    .run(database)
    .await?;

    let mut redeploy = Vec::with_capacity(saved.redeploy.len());
    let mut deployed = Vec::with_capacity(saved.redeploy.len());
    for again in saved.redeploy {
        if let Some(service) = services::find(database, &again.service_id)
            .await
            .map_err(|error| error.to_string())?
        {
            deployed.push(service.slug);
        }
        redeploy.push(DeploymentAskedResponse {
            service_id: again.service_id,
            release_id: again.release_id,
            afresh: false,
            say: String::new(),
        });
    }
    let set: Vec<&str> = asked.set.iter().map(|(name, _)| name.as_str()).collect();
    let listed = |names: Vec<&str>| match names.is_empty() {
        true => "nothing".to_string(),
        false => names.join(", "),
    };
    Ok(GroupChangedResponse {
        say: format!(
            "Set in the shared group \"{}\": {}.{} Removed: {}. {}{}{}",
            group.name,
            listed(set),
            made.say,
            listed(removed.iter().map(String::as_str).collect()),
            match deployed.is_empty() {
                true => "No running service takes it, so nothing was deployed.".to_string(),
                false => format!(
                    "A deployment is queued for each running service that takes it: {}.",
                    deployed.join(", ")
                ),
            },
            match made.values.is_empty() {
                true => String::new(),
                false => format!(
                    " {} reads what was made at {}/projects/{}/settings/environment.",
                    agent.account.username, agent.connection.issuer, project.slug
                ),
            },
            made.public
        ),
        group: group.name,
        redeploy,
    })
}
