use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::slug::Slug;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::make_env_group_request::MakeEnvGroupRequest;
use crate::features::projects::create_env_group_command::CreateEnvGroup;

/// **Values go in and never come out**, as a service's own do: the
/// answer names the group and the variables it was given.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &MakeEnvGroupRequest,
) -> Result<String, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Control).await?;
    let name = Slug::of(asked.name.trim());
    let names: Vec<String> = asked.set.iter().map(|(name, _)| name.clone()).collect();
    CreateEnvGroup {
        project: &reach.project,
        name: &name,
        env: &asked.set.iter().cloned().collect(),
    }
    .run(database)
    .await?;
    Ok(format!(
        "The shared group \"{name}\" is made in project \"{}\", holding {}. No service takes \
         it yet: set_env_groups gives it to one.",
        reach.project.slug,
        match names.is_empty() {
            true => "nothing".to_string(),
            false => names.join(", "),
        }
    ))
}
