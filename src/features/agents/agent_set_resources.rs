use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::policies::presets;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::set_resources_request::SetResourcesRequest;
use crate::features::services::set_service_resources_command::SetServiceResources;
use crate::features::services::set_service_resources_request::SetServiceResourcesRequest;
use crate::infra::deploy::Deployer;

/// The console's form sends all three every time, so what an agent left
/// out is sent as it stands. A managed engine's memory is a rung the form
/// posts in bytes, and an agent types a size like anybody.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetResourcesRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    if asked.memory.is_none() && asked.cpu.is_none() && asked.disk.is_none() {
        return Err("Name at least one of memory, cpu and disk.".into());
    }
    let managed = service.kind.is_managed();
    let memory = match (&asked.memory, service.memory_limit) {
        (Some(typed), _) if managed => presets::parse_bytes(typed)?
            .map(|bytes| bytes.to_string())
            .unwrap_or_default(),
        (Some(typed), _) => typed.trim().to_string(),
        (None, Some(held)) if managed => held.to_string(),
        (None, Some(held)) => presets::size_field(held),
        (None, None) => String::new(),
    };
    let request = SetServiceResourcesRequest {
        memory,
        cpu: match (&asked.cpu, service.cpu_millicores) {
            (Some(typed), _) => typed.trim().to_string(),
            (None, Some(held)) => presets::cores_field(held),
            (None, None) => String::new(),
        },
        disk: match (&asked.disk, service.disk_limit) {
            (Some(typed), _) if typed.trim() == "none" => String::new(),
            (Some(typed), _) => typed.trim().to_string(),
            (None, Some(held)) => presets::size_field(held),
            (None, None) => String::new(),
        },
    };
    let fresh = SetServiceResources {
        project: &project,
        service: &service,
        asked: &request,
    }
    .run(database, deployer)
    .await?;
    deployer
        .tell_holders_including(&project, &fresh, &Default::default())
        .await;
    Ok(DeploymentAskedResponse::of_a_setting(
        &fresh,
        format!(
            "\"{}\" is now promised {} of memory and {} of CPU, with {}.",
            fresh.slug,
            fresh
                .memory_limit
                .map(presets::size_field)
                .unwrap_or_else(|| "no ceiling".into()),
            fresh
                .cpu_millicores
                .map(|held| format!("{} cores", presets::cores_field(held)))
                .unwrap_or_else(|| "no ceiling".into()),
            fresh
                .disk_limit
                .map(|held| format!("{} of disk", presets::size_field(held)))
                .unwrap_or_else(|| "no ceiling on disk".into()),
        ),
    ))
}
