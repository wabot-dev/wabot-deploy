//! The bucket an agent named, in a store of a project it holds control
//! on.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::bucket::Bucket;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::bucket_named_request::BucketNamedRequest;
use crate::features::buckets::store_converged_response::StoreConvergedResponse;
use crate::infra::repositories::object_stores;

pub async fn store(
    database: &SqliteDatabase,
    agent: &Agent,
    project: &str,
    store: &str,
) -> Result<(Project, Service), String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, project, store).await?;
    if !service.kind.is_store() {
        return Err(format!(
            "\"{}\" is not a store of buckets. list_services says what each service is.",
            service.slug
        ));
    }
    Ok((project, service))
}

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &BucketNamedRequest,
) -> Result<(Project, Service, Bucket), String> {
    let (project, service) = store(database, agent, &asked.project, &asked.store).await?;
    let bucket = object_stores::bucket(database, &service.id, asked.bucket.trim())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            format!(
                "The store \"{}\" has no bucket \"{}\". list_buckets gives the ones it has.",
                service.slug, asked.bucket
            )
        })?;
    Ok((project, service, bucket))
}

/// What the running store made of a change to its rows, in a sentence.
pub fn converged(outcome: &StoreConvergedResponse) -> String {
    match outcome {
        StoreConvergedResponse::Taken => "The running store has it.".to_string(),
        StoreConvergedResponse::NotRunning => {
            "The store is not running, and takes it when it starts.".to_string()
        }
        StoreConvergedResponse::Sent(node) => {
            format!("It was sent to {node}, which runs the store and applies it shortly.")
        }
        StoreConvergedResponse::Refused(reason) => {
            format!("It is saved, and the running store refused it: {reason}")
        }
    }
}
