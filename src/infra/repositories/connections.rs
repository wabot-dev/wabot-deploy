use wabot::sqlite::rusqlite::Row;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::connection::{Connection, Field};
use crate::domain::errors::PlatformResult;
use crate::infra::clock::now_ms;

const COLUMNS: &str = "SELECT \"id\", \"service_id\", \"target_id\", \"bucket_id\", \
     \"database_user_id\", \"bucket_key_id\", \"variables\" FROM service_connection";

/// A field this node cannot read is left out rather than guessed: the
/// variable is then not set, which a service says at once, where a wrong
/// value would be said by whatever it reached.
fn read(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Connection> {
    let variables: String = row.get(6)?;
    let variables: Vec<(String, String)> = serde_json::from_str(&variables).unwrap_or_default();
    Ok(Connection {
        id: row.get(0)?,
        service_id: row.get(1)?,
        target_id: row.get(2)?,
        bucket_id: row.get(3)?,
        database_user_id: row.get(4)?,
        bucket_key_id: row.get(5)?,
        variables: variables
            .into_iter()
            .filter_map(|(name, field)| Some((name, Field::parse(&field)?)))
            .collect(),
    })
}

fn written(variables: &[(String, Field)]) -> String {
    let pairs: Vec<(&str, &str)> = variables
        .iter()
        .map(|(name, field)| (name.as_str(), field.as_str()))
        .collect();
    serde_json::to_string(&pairs).unwrap_or_else(|_| "[]".to_string())
}

async fn listed(
    database: &SqliteDatabase,
    column: &'static str,
    id: &str,
) -> PlatformResult<Vec<Connection>> {
    let id = id.to_string();
    Ok(database
        .read(move |connection| {
            connection
                .prepare(&format!(
                    "{COLUMNS} WHERE \"{column}\" = ?1 ORDER BY \"created_at\", \"id\""
                ))?
                .query_map([id], read)?
                .collect()
        })
        .await?)
}

/// What a service is connected to.
pub async fn of_service(
    database: &SqliteDatabase,
    service_id: &str,
) -> PlatformResult<Vec<Connection>> {
    listed(database, "service_id", service_id).await
}

/// Who is connected to a database or a store.
pub async fn to_target(
    database: &SqliteDatabase,
    target_id: &str,
) -> PlatformResult<Vec<Connection>> {
    listed(database, "target_id", target_id).await
}

pub async fn find(database: &SqliteDatabase, id: &str) -> PlatformResult<Option<Connection>> {
    Ok(listed(database, "id", id).await?.pop())
}

pub async fn create(database: &SqliteDatabase, connection: &Connection) -> PlatformResult<()> {
    let row = connection.clone();
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO service_connection (\"id\", \"service_id\", \"target_id\", \
                 \"bucket_id\", \"database_user_id\", \"bucket_key_id\", \"variables\", \
                 \"created_at\") VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                (
                    row.id,
                    row.service_id,
                    row.target_id,
                    row.bucket_id,
                    row.database_user_id,
                    row.bucket_key_id,
                    written(&row.variables),
                    now_ms(),
                ),
            )?;
            Ok(())
        })
        .await?;
    Ok(())
}

pub async fn set_variables(
    database: &SqliteDatabase,
    id: &str,
    variables: &[(String, Field)],
) -> PlatformResult<()> {
    let (id, variables) = (id.to_string(), written(variables));
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE service_connection SET \"variables\" = ?2 WHERE \"id\" = ?1",
                (id, variables),
            )?;
            Ok(())
        })
        .await?;
    Ok(())
}

pub async fn delete(database: &SqliteDatabase, id: &str) -> PlatformResult<()> {
    let id = id.to_string();
    database
        .write(move |connection| {
            connection.execute("DELETE FROM service_connection WHERE \"id\" = ?1", [id])?;
            Ok(())
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::database_user::Access;
    use crate::infra::repositories::{database_users, projects, services};

    #[tokio::test]
    async fn a_connection_is_read_back_and_goes_with_either_end() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = projects::create(&database, "shop").await.expect("project");
        let made = |name: &'static str| {
            let (database, project) = (database.clone(), project.id.clone());
            async move {
                services::create(
                    &database,
                    &project,
                    name,
                    "docker.io/library/nginx:alpine",
                    &[],
                )
                .await
                .expect("service")
            }
        };
        let (api, worker, orders) = (
            made("api").await,
            made("worker").await,
            made("orders").await,
        );
        for service in [&api, &worker] {
            let user = database_users::create(&database, &orders.id, &service.slug, Access::Write)
                .await
                .expect("user");
            create(
                &database,
                &Connection {
                    id: format!("cn-{}", service.slug),
                    service_id: service.id.clone(),
                    target_id: orders.id.clone(),
                    bucket_id: None,
                    database_user_id: Some(user.id),
                    bucket_key_id: None,
                    variables: vec![
                        ("DATABASE_URL".to_string(), Field::Url),
                        ("PGPASSWORD".to_string(), Field::Password),
                    ],
                },
            )
            .await
            .expect("connected");
        }
        let held = of_service(&database, &api.id).await.expect("read");
        assert_eq!(held.len(), 1);
        assert_eq!(
            held[0].variables[1],
            ("PGPASSWORD".to_string(), Field::Password)
        );
        assert_eq!(
            to_target(&database, &orders.id).await.expect("read").len(),
            2
        );

        set_variables(&database, "cn-api", &[("DB".to_string(), Field::Host)])
            .await
            .expect("set");
        assert_eq!(
            find(&database, "cn-api")
                .await
                .expect("read")
                .expect("there")
                .variables,
            vec![("DB".to_string(), Field::Host)]
        );

        services::delete(&database, &api.id).await.expect("deleted");
        assert_eq!(
            to_target(&database, &orders.id).await.expect("read").len(),
            1
        );
        services::delete(&database, &orders.id)
            .await
            .expect("deleted");
        assert!(of_service(&database, &worker.id)
            .await
            .expect("read")
            .is_empty());
    }
}
