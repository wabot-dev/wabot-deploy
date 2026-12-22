use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::service::DesiredState;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::set_env_groups_request::SetEnvGroupsRequest;
use crate::features::services::set_service_env_groups_command::SetServiceEnvGroups;
use crate::infra::repositories::env_groups;

/// By name, because a group's id is on no answer an agent reads. What the
/// groups hold is not read here either: the service takes their
/// variables, and the answer names the groups.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetEnvGroupsRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let held = env_groups::of_project(database, &project.id)
        .await
        .map_err(|error| error.to_string())?;
    let mut group_ids = Vec::with_capacity(asked.groups.len());
    let mut names = Vec::with_capacity(asked.groups.len());
    for named in &asked.groups {
        let Some(group) = held.iter().find(|group| group.name == named.trim()) else {
            return Err(format!(
                "Project \"{}\" has no group \"{named}\". The ones it has: {}.",
                project.slug,
                match held.is_empty() {
                    true => "none".to_string(),
                    false => held
                        .iter()
                        .map(|group| group.name.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            ));
        };
        if !group_ids.contains(&group.id) {
            group_ids.push(group.id.clone());
            names.push(group.name.clone());
        }
    }
    let applied = SetServiceEnvGroups {
        service: &service,
        group_ids: &group_ids,
    }
    .run(database)
    .await?;
    let running = service.desired_state == DesiredState::Running;
    Ok(DeploymentAskedResponse {
        say: format!(
            "\"{}\" now takes {}. {}",
            service.slug,
            match names.is_empty() {
                true => "no shared group".to_string(),
                false => format!("the shared variables of {}", names.join(", ")),
            },
            match running {
                true => "A deployment with them is queued; describe_service says how it went.",
                false => "It is stopped, so nothing was deployed: it reads them when it starts.",
            }
        ),
        service_id: match running {
            true => applied.service_id,
            false => String::new(),
        },
        release_id: applied.release_id,
        afresh: false,
    })
}
