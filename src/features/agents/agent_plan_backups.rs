use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::plan_backups_request::PlanBackupsRequest;
use crate::features::backups::node_user_set_backup_plan;
use crate::features::backups::set_backup_plan_request::SetBackupPlanRequest;
use crate::infra::config::Config;

/// Whether databases keep their write-ahead log is on the same form and
/// is not an agent's: changing it changes how every database on the node
/// runs. It is sent back as it is.
pub async fn run(
    database: &SqliteDatabase,
    config: &Config,
    agent: &Agent,
    asked: &PlanBackupsRequest,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let number = |asked: Option<u32>| asked.map(|asked| asked.to_string()).unwrap_or_default();
    let request = SetBackupPlanRequest {
        destination: asked.destination.clone().unwrap_or_default(),
        cadence: match asked.cadence.as_str() {
            "daily" | "weekly" => asked.cadence.clone(),
            _ => String::new(),
        },
        hour: number(asked.hour),
        weekday: number(asked.weekday),
        keep_days: number(asked.keep_days),
        archiving: crate::infra::node::settings::archiving(database).await,
    };
    node_user_set_backup_plan::run(database, config, &agent.account, &request).await?;
    Ok(format!(
        "The node's backups are {}. describe_backups reads the plan back and says how the \
         last one went.",
        match asked.cadence.as_str() {
            "daily" => "taken every day",
            "weekly" => "taken every week",
            _ => "off: none is taken on its own",
        }
    ))
}
