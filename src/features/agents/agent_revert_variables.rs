use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::revision_named_request::RevisionNamedRequest;
use crate::features::services::choose_env_revision_command::ChooseEnvRevision;
use crate::features::services::set_service_env_command::SetServiceEnv;

/// **Values go back in and none comes out.** The revision is written to
/// the service whole, as the console's button does, and the answer names
/// the variables it holds now and nothing of what they are set to.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &RevisionNamedRequest,
) -> Result<DeploymentAskedResponse, String> {
    let (_, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let env = ChooseEnvRevision {
        service: &service,
        revision_id: asked.revision.trim(),
    }
    .run(database)
    .await
    .map_err(|reason| {
        format!(
            "{reason}: describe_service lists the revisions of \"{}\".",
            service.slug
        )
    })?;
    let names: Vec<String> = env.iter().map(|(name, _)| name.clone()).collect();
    let applied = SetServiceEnv {
        service: &service,
        env,
        by: Some(&agent.account.id),
        reason: "revert",
    }
    .run(database)
    .await?;
    Ok(DeploymentAskedResponse {
        service_id: applied.service.id,
        release_id: applied.release_id,
        afresh: false,
        say: format!(
            "\"{}\" has the variables of that revision again: {}. A deployment with them is \
             queued; describe_service lists the names that are set, never their values.",
            service.slug,
            match names.is_empty() {
                true => "none".to_string(),
                false => names.join(", "),
            }
        ),
    })
}
