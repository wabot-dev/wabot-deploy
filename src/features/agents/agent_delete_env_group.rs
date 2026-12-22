use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::group_named_request::GroupNamedRequest;
use crate::features::projects::delete_env_group_command::DeleteEnvGroup;
use crate::infra::repositories::env_groups;

/// Asked first: what a group holds is read back by nothing, so deleting
/// one loses its values for good. Refused while a service takes it, as
/// the console refuses.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &GroupNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let project = reach.project;
    let Some(group) = env_groups::find(database, &project.id, asked.group.trim())
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err(format!(
            "Project \"{}\" has no shared group \"{}\". describe_project lists the ones it has.",
            project.slug, asked.group
        ));
    };
    if !confirmed {
        let taken = !env_groups::services_using(database, &group.id)
            .await
            .map_err(|error| error.to_string())?
            .is_empty();
        if !taken {
            return Ok(AgentActedResponse::Ask(format!(
                "Delete the shared group \"{}\" of project \"{}\"? Accepting deletes its {} \
                 for good: nothing reads their values back.",
                group.name,
                project.slug,
                match group.env.len() {
                    1 => "1 variable".to_string(),
                    many => format!("{many} variables"),
                }
            )));
        }
    }
    DeleteEnvGroup {
        project: &project,
        name: &group.name,
    }
    .run(database)
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "The shared group \"{}\" is deleted.",
        group.name
    )))
}
