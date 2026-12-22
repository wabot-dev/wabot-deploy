use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::command_line::CommandLine;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::set_command_request::SetCommandRequest;
use crate::features::services::set_service_process_command::SetServiceProcess;

fn half(typed: &Option<String>) -> Result<Option<CommandLine>, String> {
    CommandLine::parse(typed.as_deref().unwrap_or_default()).map_err(|error| error.to_string())
}

fn shown(half: &Option<CommandLine>) -> String {
    half.as_ref()
        .map(ToString::to_string)
        .unwrap_or_else(|| "the image's own".to_string())
}

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetCommandRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let entrypoint = half(&asked.entrypoint)?;
    let command = half(&asked.command)?;
    SetServiceProcess {
        service: &service,
        entrypoint: entrypoint.as_ref(),
        command: command.as_ref(),
    }
    .run(database)
    .await?;
    Ok(DeploymentAskedResponse::of_a_setting(
        &service,
        format!(
            "\"{}\" now runs with the entrypoint {} and the command {}.",
            service.slug,
            shown(&entrypoint),
            shown(&command)
        ),
    ))
}
