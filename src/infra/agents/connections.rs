//! The agents an account connected: listed in Your account beside the
//! devices, and withdrawn there.

use wabot::sqlite::rusqlite::{OptionalExtension, Row};
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Connection;
use crate::domain::errors::PlatformResult;
use crate::infra::clock::now_ms;

const IDLE_MS: i64 = super::IDLE_SECONDS * 1000;

const COLUMNS: &str = "\"id\", \"account_id\", \"client_id\", \"client_name\", \"issuer\", \
                       \"created_at\", \"last_used_at\", \"last_address\"";

fn decode(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Connection> {
    Ok(Connection {
        id: row.get(0)?,
        account_id: row.get(1)?,
        client_id: row.get(2)?,
        client_name: row.get(3)?,
        issuer: row.get(4)?,
        created_at: row.get(5)?,
        last_used_at: row.get(6)?,
        last_address: row.get(7)?,
    })
}

pub async fn of_account(
    database: &SqliteDatabase,
    account_id: &str,
) -> PlatformResult<Vec<Connection>> {
    let account = account_id.to_string();
    database
        .read(move |connection| {
            connection
                .prepare(&format!(
                    "SELECT {COLUMNS} FROM agent_connection \
                     WHERE \"account_id\" = ?1 AND \"revoked_at\" IS NULL \
                     AND \"last_used_at\" >= ?2 ORDER BY \"created_at\" DESC"
                ))?
                .query_map((account, now_ms() - IDLE_MS), decode)?
                .collect()
        })
        .await
        .map_err(Into::into)
}

/// A connection that is still one: not withdrawn, and used within the
/// time a connection lasts without use.
pub async fn find(database: &SqliteDatabase, id: &str) -> PlatformResult<Option<Connection>> {
    let id = id.to_string();
    database
        .read(move |connection| {
            connection
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM agent_connection WHERE \"id\" = ?1 \
                         AND \"revoked_at\" IS NULL AND \"last_used_at\" >= ?2"
                    ),
                    (id, now_ms() - IDLE_MS),
                    decode,
                )
                .optional()
        })
        .await
        .map_err(Into::into)
}

/// End one of an account's connections, and what it was. `None` when it
/// is not theirs or was already over.
pub async fn withdraw(
    database: &SqliteDatabase,
    account_id: &str,
    id: &str,
) -> PlatformResult<Option<Connection>> {
    let (account, id) = (account_id.to_string(), id.to_string());
    database
        .write(move |connection| {
            let found = connection
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM agent_connection WHERE \"id\" = ?1 \
                         AND \"account_id\" = ?2 AND \"revoked_at\" IS NULL"
                    ),
                    (&id, &account),
                    decode,
                )
                .optional()?;
            if found.is_some() {
                super::store::end(connection, &id)?;
            }
            Ok(found)
        })
        .await
        .map_err(Into::into)
}

/// End every connection of an account: what signing somebody out
/// everywhere has to mean, because an agent's token sits on the same
/// laptop their session did.
pub async fn withdraw_all(database: &SqliteDatabase, account_id: &str) -> PlatformResult<usize> {
    let account = account_id.to_string();
    database
        .write(move |connection| {
            let live: Vec<String> = connection
                .prepare(
                    "SELECT \"id\" FROM agent_connection \
                     WHERE \"account_id\" = ?1 AND \"revoked_at\" IS NULL",
                )?
                .query_map([account], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            for id in &live {
                super::store::end(connection, id)?;
            }
            Ok(live.len())
        })
        .await
        .map_err(Into::into)
}

/// A call arrived on this connection, from here.
pub async fn seen(
    database: &SqliteDatabase,
    id: &str,
    address: Option<&str>,
) -> PlatformResult<()> {
    let (id, address) = (id.to_string(), address.map(str::to_string));
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE agent_connection SET \"last_used_at\" = ?2, \
                 \"last_address\" = COALESCE(?3, \"last_address\") WHERE \"id\" = ?1",
                (id, now_ms(), address),
            )?;
            Ok(())
        })
        .await
        .map_err(Into::into)
}
