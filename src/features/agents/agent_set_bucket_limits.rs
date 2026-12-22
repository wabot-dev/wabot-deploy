use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::policies::presets;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_bucket;
use crate::features::agents::bucket_named_request::BucketNamedRequest;
use crate::features::agents::set_bucket_limits_request::SetBucketLimitsRequest;
use crate::features::buckets::set_bucket_rules_command::SetBucketRules;
use crate::features::buckets::set_bucket_rules_request::SetBucketRulesRequest;

fn days(asked: Option<u32>, held: Option<u32>) -> Option<u32> {
    match asked {
        Some(0) => None,
        Some(days) => Some(days),
        None => held,
    }
}

fn typed(days: Option<u32>) -> String {
    days.map(|days| days.to_string()).unwrap_or_default()
}

fn span(days: u32) -> String {
    match days {
        1 => "1 day".to_string(),
        days => format!("{days} days"),
    }
}

fn kept(days: Option<u32>) -> String {
    match days {
        Some(days) => format!("for {}", span(days)),
        None => "for ever".to_string(),
    }
}

/// **A shorter life asks first**: the store deletes what is already
/// older than it. Which pages may reach the bucket from a browser is
/// sent back as it stands, because that is who may read it.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetBucketLimitsRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let named = BucketNamedRequest {
        project: asked.project.clone(),
        store: asked.store.clone(),
        bucket: asked.bucket.clone(),
    };
    let (project, service, bucket) = agent_finds_a_bucket::run(database, agent, &named).await?;
    if asked.max_size.is_none() && asked.expire_days.is_none() && asked.abort_uploads_days.is_none()
    {
        return Err("Name at least one of max_size, expire_days and abort_uploads_days.".into());
    }
    let expire = days(asked.expire_days, bucket.expire_days);
    let abort = days(asked.abort_uploads_days, bucket.abort_uploads_days);
    let sooner = match (expire, bucket.expire_days) {
        (Some(wanted), Some(held)) => wanted < held,
        (Some(_), None) => true,
        (None, _) => false,
    };
    if sooner && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Have the bucket \"{}\" of the store \"{}\" in project \"{}\" delete what it holds \
             after {}? It keeps things {} now, and accepting deletes what is already older \
             than that.",
            bucket.name.as_str(),
            service.slug,
            project.slug,
            expire.map(span).unwrap_or_default(),
            kept(bucket.expire_days)
        )));
    }
    let request = SetBucketRulesRequest {
        max_size: match &asked.max_size {
            Some(size) => size.trim().to_string(),
            None => presets::size_field(bucket.max_size),
        },
        cors_origins: bucket
            .cors_origins
            .iter()
            .map(|origin| origin.as_str().to_string())
            .collect::<Vec<_>>()
            .join("\n"),
        expire_days: typed(expire),
        abort_uploads_days: typed(abort),
    };
    let outcome = SetBucketRules {
        service: &service,
        bucket: &bucket,
        asked: &request,
    }
    .run(database)
    .await?;
    Ok(AgentActedResponse::Done(format!(
        "The bucket \"{}\" may hold {}, keeps what it holds {} and an unfinished upload {}. {}",
        bucket.name.as_str(),
        request.max_size,
        kept(expire),
        kept(abort),
        agent_finds_a_bucket::converged(&outcome)
    )))
}
