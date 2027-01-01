use wabot::sqlite::rusqlite::Row;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::database_user::{Access, DatabaseUser};
use crate::domain::errors::{PlatformError, PlatformResult};
use crate::infra::clock::now_ms;

pub const ALREADY_NAMED: &str = "this database already has a user by that name";

const COLUMNS: &str =
    "SELECT \"id\", \"service_id\", \"name\", \"password\", \"access\" FROM database_user";

fn read(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<DatabaseUser> {
    let access: String = row.get(4)?;
    Ok(DatabaseUser {
        id: row.get(0)?,
        service_id: row.get(1)?,
        name: row.get(2)?,
        password: row.get(3)?,
        access: Access::kept(&access),
    })
}

pub async fn of_database(
    database: &SqliteDatabase,
    service_id: &str,
) -> PlatformResult<Vec<DatabaseUser>> {
    let service_id = service_id.to_string();
    Ok(database
        .read(move |connection| {
            connection
                .prepare(&format!(
                    "{COLUMNS} WHERE \"service_id\" = ?1 ORDER BY \"name\""
                ))?
                .query_map([service_id], read)?
                .collect()
        })
        .await?)
}

pub async fn find(database: &SqliteDatabase, id: &str) -> PlatformResult<Option<DatabaseUser>> {
    let id = id.to_string();
    Ok(database
        .read(move |connection| {
            let mut found = connection
                .prepare(&format!("{COLUMNS} WHERE \"id\" = ?1"))?
                .query_map([id], read)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(found.pop())
        })
        .await?)
}

/// The password is minted here and is alphanumeric, which is what lets a
/// statement and a connection string carry it unescaped.
pub async fn create(
    database: &SqliteDatabase,
    service_id: &str,
    name: &str,
    access: Access,
) -> PlatformResult<DatabaseUser> {
    let user = DatabaseUser {
        id: format!("dbu-{}", wabot::prelude::password::generate(12)),
        service_id: service_id.to_string(),
        name: name.to_string(),
        password: wabot::prelude::password::generate(32),
        access,
    };
    let row = user.clone();
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO database_user \
                 (\"id\", \"service_id\", \"name\", \"password\", \"access\", \"created_at\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (
                    row.id,
                    row.service_id,
                    row.name,
                    row.password,
                    row.access.as_str(),
                    now_ms(),
                ),
            )?;
            Ok(())
        })
        .await
        .map_err(|error| match error.to_string().contains("UNIQUE") {
            true => PlatformError::Refused(ALREADY_NAMED.into()),
            false => PlatformError::Storage(error),
        })?;
    Ok(user)
}

pub async fn set_access(database: &SqliteDatabase, id: &str, access: Access) -> PlatformResult<()> {
    let id = id.to_string();
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE database_user SET \"access\" = ?2 WHERE \"id\" = ?1",
                (id, access.as_str()),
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
            connection.execute("DELETE FROM database_user WHERE \"id\" = ?1", [id])?;
            Ok(())
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn a_database() -> (SqliteDatabase, String) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let service = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "orders",
            "docker.io/library/postgres:17-alpine",
            &[],
        )
        .await
        .expect("service");
        (database, service.id)
    }

    #[tokio::test]
    async fn a_database_has_one_user_by_a_name() {
        let (database, orders) = a_database().await;
        let made = create(&database, &orders, "reports", Access::Read)
            .await
            .expect("made");
        assert_eq!(made.password.len(), 32);
        assert!(made.password.chars().all(|c| c.is_ascii_alphanumeric()));
        let again = create(&database, &orders, "reports", Access::All).await;
        assert!(
            matches!(again, Err(PlatformError::Refused(ref why)) if why == ALREADY_NAMED),
            "{again:?}"
        );
        set_access(&database, &made.id, Access::Write)
            .await
            .expect("set");
        let kept = of_database(&database, &orders).await.expect("read");
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].access, Access::Write);
        assert_eq!(kept[0].password, made.password);
    }

    #[tokio::test]
    async fn a_databases_users_go_with_it() {
        let (database, orders) = a_database().await;
        let made = create(&database, &orders, "reports", Access::Read)
            .await
            .expect("made");
        crate::infra::repositories::services::delete(&database, &orders)
            .await
            .expect("deleted");
        assert_eq!(find(&database, &made.id).await.expect("read"), None);
    }
}
