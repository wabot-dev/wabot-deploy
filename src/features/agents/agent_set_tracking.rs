use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::set_tracking_request::SetTrackingRequest;
use crate::features::services::set_service_tracking_command::SetServiceTracking;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetTrackingRequest,
) -> Result<String, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    if asked.tag.is_none() && asked.auto_deploy.is_none() {
        return Err("Name the tag, whether a push deploys on its own, or both.".into());
    }
    let tag = match &asked.tag {
        Some(typed) if typed.trim() == "*" => String::new(),
        Some(typed) => typed.trim().to_string(),
        None => service.track_tag.clone().unwrap_or_default(),
    };
    let auto_deploy = asked.auto_deploy.unwrap_or(service.auto_deploy);
    SetServiceTracking {
        service: &service,
        tag: &tag,
        auto_deploy,
    }
    .run(database)
    .await?;
    Ok(format!(
        "A push to \"{}\" {} now {}.",
        service.slug,
        match tag.is_empty() {
            true => "under any tag".to_string(),
            false => format!("tagged {tag}"),
        },
        match auto_deploy {
            true => "is deployed on its own",
            false => "waits for somebody to deploy it",
        }
    ))
}
