use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::buckets_listed_response::{BucketsListedResponse, Held};
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::infra::repositories::object_stores;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ServiceNamedRequest,
) -> Result<BucketsListedResponse, String> {
    let (project, service) =
        agent_finds_a_service::run(database, agent, asked, AgentLevel::Queries).await?;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let Some(store) = object_stores::of_service(database, &service.id)
        .await
        .map_err(said)?
    else {
        return Err(format!(
            "\"{}\" is not a store of buckets. list_services says what each service is.",
            service.slug
        ));
    };
    let measured = object_stores::measured(database, &service.id)
        .await
        .map_err(said)?;
    let mut buckets = Vec::new();
    for bucket in object_stores::buckets(database, &service.id)
        .await
        .map_err(said)?
    {
        let counted = measured
            .iter()
            .find(|counted| counted.name == bucket.name.as_str());
        buckets.push(Held {
            keys: object_stores::keys(database, &bucket.id)
                .await
                .map_err(said)?
                .into_iter()
                .map(|key| key.name)
                .collect(),
            objects: counted.map(|counted| counted.objects),
            bytes: counted.map(|counted| counted.bytes),
            bucket: bucket.name.as_str().to_string(),
            max_size_bytes: bucket.max_size,
            public: bucket.public,
            public_hostname: bucket.public_hostname,
            expire_days: bucket.expire_days,
            abort_uploads_days: bucket.abort_uploads_days,
            cors_origins: bucket
                .cors_origins
                .iter()
                .map(|origin| origin.as_str().to_string())
                .collect(),
        });
    }
    Ok(BucketsListedResponse {
        domain: store.domain,
        disk_bytes: service.disk_limit,
        reserved_bytes: object_stores::reserved(database, &service.id)
            .await
            .map_err(said)?,
        buckets,
        in_the_console: format!(
            "connect_service gives a service of the project a key of its own. Any other key, \
             making a bucket public, which pages may reach it from a browser, and who may \
             connect to the store are a person's, at {}/projects/{}/services/{}/buckets.",
            agent.connection.issuer, project.slug, service.slug
        ),
        project: project.slug,
        store: service.slug,
    })
}
