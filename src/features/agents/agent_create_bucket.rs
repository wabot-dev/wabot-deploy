use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_finds_a_bucket;
use crate::features::agents::make_bucket_request::MakeBucketRequest;
use crate::features::buckets::create_bucket_command::CreateBucket;
use crate::features::buckets::create_bucket_request::CreateBucketRequest;
use crate::infra::deploy::Deployer;

/// Born private and with no key. Making it public and minting a key are
/// who may read it, and are a person's.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &MakeBucketRequest,
) -> Result<String, String> {
    let (project, service) =
        agent_finds_a_bucket::store(database, agent, &asked.project, &asked.store).await?;
    let request = CreateBucketRequest {
        name: asked.name.trim().to_string(),
        max_size: asked.max_size.trim().to_string(),
    };
    let (bucket, outcome) = CreateBucket {
        service: &service,
        asked: &request,
    }
    .run(database)
    .await?;
    deployer.tell_edges(&service).await;
    deployer.sync_routes().await;
    Ok(format!(
        "The bucket \"{}\" is made in the store \"{}\". {} It is private and has no key: \
         connect_service gives a service of the project one of its own, and any other key, \
         and making it public, are a person's, at {}/projects/{}/services/{}/buckets/{}.",
        bucket.name.as_str(),
        service.slug,
        agent_finds_a_bucket::converged(&outcome),
        agent.connection.issuer,
        project.slug,
        service.slug,
        bucket.name.as_str()
    ))
}
