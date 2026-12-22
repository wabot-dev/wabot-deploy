use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::policies::presets;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::set_log_settings_request::SetLogSettingsRequest;
use crate::features::services::set_service_logs_command::SetServiceLogs;

/// **No deployment is queued**, as the console's form queues none: this
/// puts a process between a running container and its log, and
/// restarting a service because a setting about its log changed would be
/// the setting doing more than it said.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetLogSettingsRequest,
) -> Result<String, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    if asked.budget.is_none() && asked.timestamps.is_none() {
        return Err("Name the budget, whether lines are timestamped, or both.".into());
    }
    let budget = match &asked.budget {
        Some(typed) if typed.trim() == "default" => String::new(),
        Some(typed) => typed.trim().to_string(),
        None => service
            .log_budget
            .map(presets::size_field)
            .unwrap_or_default(),
    };
    let timestamps = asked.timestamps.unwrap_or(service.log_timestamps);
    SetServiceLogs {
        service: &service,
        budget: &budget,
        timestamps,
    }
    .run(database)
    .await?;
    Ok(format!(
        "\"{}\" keeps {} of what each copy prints, {}. It takes effect at its next \
         deployment: nothing was deployed.",
        service.slug,
        match budget.is_empty() {
            true => "the node's default".to_string(),
            false => budget,
        },
        match timestamps {
            true => "each line stamped with its time",
            false => "with no timestamps",
        }
    ))
}
