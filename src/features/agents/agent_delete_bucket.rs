use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_bucket;
use crate::features::agents::bucket_named_request::BucketNamedRequest;
use crate::features::buckets::delete_bucket_command::DeleteBucket;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::object_stores;

/// Asked first. The store refuses a bucket that holds anything, so what
/// goes with a yes is its name, its settings and its keys, and never an
/// object.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &BucketNamedRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service, bucket) = agent_finds_a_bucket::run(database, agent, asked).await?;
    if !confirmed {
        let keys = object_stores::keys(database, &bucket.id)
            .await
            .map_err(|error| error.to_string())?
            .len();
        return Ok(AgentActedResponse::Ask(format!(
            "Delete the bucket \"{}\" of the store \"{}\" in project \"{}\"? Accepting deletes \
             it with its settings and {}; it is refused if the bucket holds anything.",
            bucket.name.as_str(),
            service.slug,
            project.slug,
            match keys {
                0 => "no key".to_string(),
                1 => "its 1 key".to_string(),
                many => format!("its {many} keys"),
            }
        )));
    }
    DeleteBucket {
        service: &service,
        bucket: &bucket,
    }
    .run(database)
    .await?;
    deployer.sync_routes().await;
    Ok(AgentActedResponse::Done(format!(
        "The bucket \"{}\" is deleted.",
        bucket.name.as_str()
    )))
}
