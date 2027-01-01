//! What a service's connections set, worked out when it is deployed.
//!
//! A connection is a reference (`domain::entities::connection`), so every
//! value here is read off the rows as they are now: the database's name,
//! who signs its certificate, the user made for this service, the bucket
//! and its key. Nothing of it is kept, which is the point — a string
//! copied the day of the connection is wrong the day any of those moves.

use std::collections::BTreeMap;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::connection::{Connection, Field};
use crate::domain::entities::database::Database;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::domain::errors::PlatformResult;
use crate::domain::policies::garage;
use crate::infra::deploy::hosts;
use crate::infra::repositories::{
    connections, database_users, databases, object_stores, projects, services,
};

/// The name a client inside the project reaches a database by, and the
/// read pool's: the qualified one when it has one, because that is on the
/// certificate whoever signed it, and the short one otherwise.
pub fn reached_at(names: &[String]) -> Option<(String, Option<String>)> {
    let is_pool = |name: &&String| {
        name.split('.')
            .next()
            .is_some_and(|first| first.ends_with(hosts::READ_ONLY))
    };
    let parts = |name: &&String| name.split('.').count();
    let named = |pool: bool| {
        names
            .iter()
            .find(|name| is_pool(name) == pool && parts(name) > 2)
            .or_else(|| {
                names
                    .iter()
                    .filter(|name| is_pool(name) == pool && parts(name) == 2)
                    .min_by_key(|name| name.len())
            })
            .cloned()
    };
    Some((named(false)?, named(true)))
}

/// One fact of a database, as the user made for a connection sees it.
pub fn of_a_database(
    row: &Database,
    names: &[String],
    signs_here: bool,
    user: &str,
    password: &str,
    field: Field,
) -> Option<String> {
    let (primary, pool) = reached_at(names)?;
    match field {
        Field::Url => Some(row.url_as(user, password, &primary, signs_here)),
        Field::UrlRead => row
            .engine
            .has_standbys()
            .then_some(pool)
            .flatten()
            .map(|pool| row.url_as(user, password, &pool, signs_here)),
        Field::Host => Some(primary),
        Field::Port => Some(row.engine.port().to_string()),
        Field::User => Some(user.to_string()),
        Field::Password => Some(password.to_string()),
        Field::Database => Some(row.database_name.clone()),
        _ => None,
    }
}

/// Where a service of the project reaches a store: its own name on the
/// project's network, which no list of who may connect stands before.
pub fn endpoint_of(store: &Service, project: &Project) -> String {
    format!("http://{}.{}:{}", store.slug, project.slug, garage::S3_PORT)
}

/// Every variable a service's connections set. One whose thing is gone,
/// or whose field this node cannot answer, is left out: an unset variable
/// is said by the service at once, and a wrong one by whatever it reached.
pub async fn environment(
    database: &SqliteDatabase,
    service: &Service,
) -> PlatformResult<BTreeMap<String, String>> {
    let mut env = BTreeMap::new();
    for connection in connections::of_service(database, &service.id).await? {
        for (name, value) in values_of(database, &connection).await? {
            env.insert(name, value);
        }
    }
    Ok(env)
}

async fn values_of(
    database: &SqliteDatabase,
    connection: &Connection,
) -> PlatformResult<Vec<(String, String)>> {
    let Some(target) = services::find(database, &connection.target_id).await? else {
        return Ok(Vec::new());
    };
    let Some(project) = projects::find(database, &target.project_id).await? else {
        return Ok(Vec::new());
    };
    let answer: Box<dyn Fn(Field) -> Option<String> + Send> =
        match (&connection.database_user_id, &connection.bucket_key_id) {
            (Some(user), _) => {
                let (Some(row), Some(user)) = (
                    databases::of_service(database, &target.id).await?,
                    database_users::find(database, user).await?,
                ) else {
                    return Ok(Vec::new());
                };
                let names =
                    crate::infra::deploy::certificate_names(database, &project, &target).await;
                let signs_here = match names.first() {
                    Some(name) => matches!(
                        crate::infra::edge::policy::for_name(database, name)
                            .await
                            .renew_with,
                        crate::infra::edge::policy::RenewWith::SelfSigned
                    ),
                    None => false,
                };
                Box::new(move |field| {
                    of_a_database(&row, &names, signs_here, &user.name, &user.password, field)
                })
            }
            (None, Some(key)) => {
                let Some(bucket) = connection.bucket_id.as_deref() else {
                    return Ok(Vec::new());
                };
                let Some(bucket) = object_stores::buckets(database, &target.id)
                    .await?
                    .into_iter()
                    .find(|held| held.id == bucket)
                else {
                    return Ok(Vec::new());
                };
                let Some(key) = object_stores::keys(database, &bucket.id)
                    .await?
                    .into_iter()
                    .find(|held| &held.id == key)
                else {
                    return Ok(Vec::new());
                };
                let endpoint = endpoint_of(&target, &project);
                Box::new(move |field| match field {
                    Field::Endpoint => Some(endpoint.clone()),
                    Field::Region => Some(garage::REGION.to_string()),
                    Field::Bucket => Some(bucket.name.to_string()),
                    Field::AccessKey => Some(key.access_key_id.clone()),
                    Field::SecretKey => Some(key.secret_key.clone()),
                    _ => None,
                })
            }
            (None, None) => return Ok(Vec::new()),
        };
    Ok(connection
        .variables
        .iter()
        .filter_map(|(name, field)| Some((name.clone(), answer(*field)?)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(of: &[&str]) -> Vec<String> {
        of.iter().map(|name| name.to_string()).collect()
    }

    /// The qualified name is the only one a public authority signs, so a
    /// string with the short one fails `verify-full` there.
    #[test]
    fn a_database_is_reached_by_its_qualified_name_when_it_has_one() {
        let named = names(&[
            "orders.shop.node.example",
            "orders",
            "orders.shop",
            "orders-ro.shop.node.example",
            "orders-ro",
            "orders-ro.shop",
        ]);
        assert_eq!(
            reached_at(&named),
            Some((
                "orders.shop.node.example".to_string(),
                Some("orders-ro.shop.node.example".to_string())
            ))
        );
        let on_a_node_with_no_domain =
            names(&["orders", "orders.shop", "orders-ro", "orders-ro.shop"]);
        assert_eq!(
            reached_at(&on_a_node_with_no_domain),
            Some((
                "orders.shop".to_string(),
                Some("orders-ro.shop".to_string())
            ))
        );
        assert_eq!(reached_at(&[]), None);
    }
}
