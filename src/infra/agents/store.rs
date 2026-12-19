//! What the authorization server keeps, in this node's database.
//!
//! The addon counts in seconds and this database in milliseconds. A
//! column the addon alone reads holds seconds; one a page reads holds
//! milliseconds, converted here and nowhere else.

use std::sync::Arc;

use async_trait::async_trait;
use wabot::sqlite::rusqlite::{Connection as Sqlite, OptionalExtension, Row};
use wabot::sqlite::SqliteDatabase;
use wabot_addon_mcp_oauth::{
    Authorization, AuthorizationStatus, Client, ClientKind, Family, OAuthStore, Rotation,
    StoreError,
};

use crate::infra::clock::now_ms;

/// A refresh token that was exchanged is kept this long: presenting it
/// again is how a stolen one is noticed, and nobody presents one a week
/// old by accident.
const ROTATED_KEPT_MS: i64 = 7 * 86_400_000;

/// A request to connect that lapsed is kept a day, so a client redeeming
/// late is told its code expired rather than that it never existed.
const LAPSED_KEPT_SECONDS: i64 = 86_400;

/// A client that registered and never connected anybody is forgotten
/// after a day: registering costs a stranger nothing.
const UNUSED_CLIENT_MS: i64 = 86_400_000;

pub struct AgentStore {
    database: Arc<SqliteDatabase>,
}

impl AgentStore {
    pub fn new(database: Arc<SqliteDatabase>) -> Self {
        Self { database }
    }
}

fn failed(error: impl std::fmt::Display) -> StoreError {
    StoreError::new(error)
}

fn list(text: &str) -> Vec<String> {
    text.split(' ')
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

const CLIENT: &str =
    "\"client_id\", \"kind\", \"name\", \"uri\", \"logo_uri\", \"redirect_uris\", \"fresh_until\"";

fn client(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Client> {
    let kind: String = row.get(1)?;
    let redirect_uris: String = row.get(5)?;
    Ok(Client {
        client_id: row.get(0)?,
        kind: ClientKind::named(&kind).unwrap_or(ClientKind::Registered),
        name: row.get(2)?,
        uri: row.get(3)?,
        logo_uri: row.get(4)?,
        redirect_uris: serde_json::from_str(&redirect_uris).unwrap_or_default(),
        fresh_until: row.get(6)?,
    })
}

const AUTHORIZATION: &str = "\"id\", \"status\", \"client_id\", \"redirect_uri\", \"state\", \
     \"code_challenge\", \"issuer\", \"resource\", \"scope\", \"binding\", \"subject\", \
     \"code_hash\", \"expires_at\", \"family\"";

fn authorization(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Authorization> {
    let status: String = row.get(1)?;
    let scope: String = row.get(8)?;
    Ok(Authorization {
        id: row.get(0)?,
        // A status this version does not know is one nothing can be done
        // with.
        status: AuthorizationStatus::named(&status).unwrap_or(AuthorizationStatus::Denied),
        client_id: row.get(2)?,
        redirect_uri: row.get(3)?,
        state: row.get(4)?,
        code_challenge: row.get(5)?,
        issuer: row.get(6)?,
        resource: row.get(7)?,
        scope: list(&scope),
        binding: row.get(9)?,
        subject: row.get(10)?,
        code_hash: row.get(11)?,
        expires_at: row.get(12)?,
        family: row.get(13)?,
    })
}

/// End a connection inside a write that is already open: the row says
/// when, its tokens go, and whatever it was granted or was asking for is
/// withdrawn with it.
pub(super) fn end(connection: &Sqlite, id: &str) -> wabot::sqlite::rusqlite::Result<bool> {
    let ended = connection.execute(
        "UPDATE agent_connection SET \"revoked_at\" = ?2 \
         WHERE \"id\" = ?1 AND \"revoked_at\" IS NULL",
        (id, now_ms()),
    )?;
    connection.execute("DELETE FROM agent_token WHERE \"connection_id\" = ?1", [id])?;
    connection.execute(
        "UPDATE agent_grant SET \"status\" = 'withdrawn', \"answered_at\" = ?2 \
         WHERE \"connection_id\" = ?1 AND \"status\" IN ('pending', 'approved')",
        (id, now_ms()),
    )?;
    Ok(ended > 0)
}

#[async_trait]
impl OAuthStore for AgentStore {
    async fn client(&self, client_id: &str) -> Result<Option<Client>, StoreError> {
        let id = client_id.to_string();
        self.database
            .read(move |connection| {
                connection
                    .query_row(
                        &format!("SELECT {CLIENT} FROM agent_client WHERE \"client_id\" = ?1"),
                        [id],
                        client,
                    )
                    .optional()
            })
            .await
            .map_err(failed)
    }

    async fn save_client(&self, client: &Client) -> Result<(), StoreError> {
        let client = client.clone();
        self.database
            .write(move |connection| {
                connection.execute(
                    "DELETE FROM agent_client WHERE \"used_at\" IS NULL AND \"created_at\" < ?1",
                    [now_ms() - UNUSED_CLIENT_MS],
                )?;
                connection.execute(
                    "INSERT INTO agent_client (\"client_id\", \"kind\", \"name\", \"uri\", \
                     \"logo_uri\", \"redirect_uris\", \"fresh_until\", \"created_at\") \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                     ON CONFLICT (\"client_id\") DO UPDATE SET \
                       \"kind\" = excluded.\"kind\", \"name\" = excluded.\"name\", \
                       \"uri\" = excluded.\"uri\", \"logo_uri\" = excluded.\"logo_uri\", \
                       \"redirect_uris\" = excluded.\"redirect_uris\", \
                       \"fresh_until\" = excluded.\"fresh_until\"",
                    (
                        &client.client_id,
                        client.kind.name(),
                        &client.name,
                        &client.uri,
                        &client.logo_uri,
                        serde_json::to_string(&client.redirect_uris).unwrap_or_default(),
                        client.fresh_until,
                        now_ms(),
                    ),
                )?;
                Ok(())
            })
            .await
            .map_err(failed)
    }

    async fn create_authorization(&self, asked: &Authorization) -> Result<(), StoreError> {
        let asked = asked.clone();
        self.database
            .write(move |connection| {
                connection.execute(
                    "DELETE FROM agent_authorization WHERE \"expires_at\" < ?1",
                    [now_ms() / 1000 - LAPSED_KEPT_SECONDS],
                )?;
                connection.execute(
                    &format!(
                        "INSERT INTO agent_authorization ({AUTHORIZATION}) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)"
                    ),
                    (
                        &asked.id,
                        asked.status.name(),
                        &asked.client_id,
                        &asked.redirect_uri,
                        &asked.state,
                        &asked.code_challenge,
                        &asked.issuer,
                        &asked.resource,
                        asked.scope.join(" "),
                        &asked.binding,
                        &asked.subject,
                        &asked.code_hash,
                        asked.expires_at,
                        &asked.family,
                    ),
                )?;
                Ok(())
            })
            .await
            .map_err(failed)
    }

    async fn authorization(&self, id: &str) -> Result<Option<Authorization>, StoreError> {
        let id = id.to_string();
        self.database
            .read(move |connection| {
                connection
                    .query_row(
                        &format!(
                            "SELECT {AUTHORIZATION} FROM agent_authorization WHERE \"id\" = ?1"
                        ),
                        [id],
                        authorization,
                    )
                    .optional()
            })
            .await
            .map_err(failed)
    }

    async fn authorization_by_code(
        &self,
        code_hash: &str,
    ) -> Result<Option<Authorization>, StoreError> {
        let hash = code_hash.to_string();
        self.database
            .read(move |connection| {
                connection
                    .query_row(
                        &format!(
                            "SELECT {AUTHORIZATION} FROM agent_authorization \
                             WHERE \"code_hash\" = ?1"
                        ),
                        [hash],
                        authorization,
                    )
                    .optional()
            })
            .await
            .map_err(failed)
    }

    async fn advance_authorization(
        &self,
        from: AuthorizationStatus,
        to: &Authorization,
    ) -> Result<bool, StoreError> {
        let to = to.clone();
        self.database
            .write(move |connection| {
                connection.execute(
                    "UPDATE agent_authorization SET \"status\" = ?3, \"subject\" = ?4, \
                     \"code_hash\" = ?5, \"expires_at\" = ?6, \"family\" = ?7 \
                     WHERE \"id\" = ?1 AND \"status\" = ?2",
                    (
                        &to.id,
                        from.name(),
                        to.status.name(),
                        &to.subject,
                        &to.code_hash,
                        to.expires_at,
                        &to.family,
                    ),
                )
            })
            .await
            .map(|changed| changed > 0)
            .map_err(failed)
    }

    /// A family is a connection. **The same client connecting again for
    /// the same account at the same name takes the place of the one it
    /// had**, so the list somebody reads has one row per agent, and a
    /// code that leaked cannot add a second connection beside the first
    /// without ending it.
    async fn open_family(&self, family: &Family) -> Result<(), StoreError> {
        let family = family.clone();
        self.database
            .write(move |connection| {
                let before: Vec<String> = connection
                    .prepare(
                        "SELECT \"id\" FROM agent_connection WHERE \"account_id\" = ?1 \
                         AND \"client_id\" = ?2 AND \"issuer\" = ?3 AND \"revoked_at\" IS NULL",
                    )?
                    .query_map(
                        (&family.subject, &family.client_id, &family.issuer),
                        |row| row.get(0),
                    )?
                    .collect::<Result<_, _>>()?;
                for id in before {
                    end(connection, &id)?;
                }
                let name: Option<String> = connection
                    .query_row(
                        "SELECT \"name\" FROM agent_client WHERE \"client_id\" = ?1",
                        [&family.client_id],
                        |row| row.get(0),
                    )
                    .optional()?
                    .flatten();
                connection.execute(
                    "INSERT INTO agent_connection (\"id\", \"account_id\", \"client_id\", \
                     \"client_name\", \"issuer\", \"resource\", \"scope\", \"created_at\", \
                     \"last_used_at\") VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    (
                        &family.id,
                        &family.subject,
                        &family.client_id,
                        name.unwrap_or_else(|| family.client_id.clone()),
                        &family.issuer,
                        &family.resource,
                        family.scope.join(" "),
                        now_ms(),
                    ),
                )?;
                connection.execute(
                    "UPDATE agent_client SET \"used_at\" = ?2 WHERE \"client_id\" = ?1",
                    (&family.client_id, now_ms()),
                )?;
                Ok(())
            })
            .await
            .map_err(failed)
    }

    async fn family(&self, id: &str) -> Result<Option<Family>, StoreError> {
        let id = id.to_string();
        self.database
            .read(move |connection| {
                connection
                    .query_row(
                        "SELECT \"id\", \"client_id\", \"account_id\", \"issuer\", \"resource\", \
                         \"scope\", \"created_at\", \"last_used_at\", \"revoked_at\" IS NOT NULL \
                         FROM agent_connection WHERE \"id\" = ?1",
                        [id],
                        |row| {
                            let scope: String = row.get(5)?;
                            Ok(Family {
                                id: row.get(0)?,
                                client_id: row.get(1)?,
                                subject: row.get(2)?,
                                issuer: row.get(3)?,
                                resource: row.get(4)?,
                                scope: list(&scope),
                                created_at: row.get::<_, i64>(6)? / 1000,
                                last_used_at: row.get::<_, i64>(7)? / 1000,
                                revoked: row.get(8)?,
                            })
                        },
                    )
                    .optional()
            })
            .await
            .map_err(failed)
    }

    async fn touch_family(&self, id: &str, now: i64) -> Result<(), StoreError> {
        let id = id.to_string();
        self.database
            .write(move |connection| {
                connection.execute(
                    "UPDATE agent_connection SET \"last_used_at\" = ?2 WHERE \"id\" = ?1",
                    (id, now * 1000),
                )?;
                Ok(())
            })
            .await
            .map_err(failed)
    }

    async fn revoke_family(&self, id: &str) -> Result<(), StoreError> {
        let id = id.to_string();
        self.database
            .write(move |connection| end(connection, &id).map(|_| ()))
            .await
            .map_err(failed)
    }

    async fn add_refresh_token(&self, token_hash: &str, family: &str) -> Result<(), StoreError> {
        let (hash, family) = (token_hash.to_string(), family.to_string());
        self.database
            .write(move |connection| {
                connection.execute(
                    "INSERT INTO agent_token (\"hash\", \"connection_id\", \"kind\", \"created_at\") \
                     VALUES (?1, ?2, 'refresh', ?3)",
                    (hash, family, now_ms()),
                )?;
                Ok(())
            })
            .await
            .map_err(failed)
    }

    async fn rotate_refresh_token(&self, token_hash: &str) -> Result<Rotation, StoreError> {
        let hash = token_hash.to_string();
        self.database
            .write(move |connection| {
                let spent = connection.execute(
                    "UPDATE agent_token SET \"live\" = 0 \
                     WHERE \"hash\" = ?1 AND \"kind\" = 'refresh' AND \"live\" = 1",
                    [&hash],
                )?;
                let family: Option<String> = connection
                    .query_row(
                        "SELECT \"connection_id\" FROM agent_token \
                         WHERE \"hash\" = ?1 AND \"kind\" = 'refresh'",
                        [&hash],
                        |row| row.get(0),
                    )
                    .optional()?;
                Ok(match (family, spent > 0) {
                    (Some(family), true) => Rotation::Rotated { family },
                    (Some(family), false) => Rotation::Reused { family },
                    (None, _) => Rotation::Unknown,
                })
            })
            .await
            .map_err(failed)
    }

    async fn refresh_token_family(&self, token_hash: &str) -> Result<Option<String>, StoreError> {
        let hash = token_hash.to_string();
        self.database
            .read(move |connection| {
                connection
                    .query_row(
                        "SELECT \"connection_id\" FROM agent_token \
                         WHERE \"hash\" = ?1 AND \"kind\" = 'refresh'",
                        [hash],
                        |row| row.get(0),
                    )
                    .optional()
            })
            .await
            .map_err(failed)
    }

    async fn add_access_token(
        &self,
        token_hash: &str,
        family: &str,
        expires_at: i64,
    ) -> Result<(), StoreError> {
        let (hash, family) = (token_hash.to_string(), family.to_string());
        self.database
            .write(move |connection| {
                let now = now_ms();
                connection.execute(
                    "DELETE FROM agent_token WHERE (\"kind\" = 'access' AND \"expires_at\" < ?1) \
                     OR (\"kind\" = 'refresh' AND \"live\" = 0 AND \"created_at\" < ?2)",
                    (now / 1000, now - ROTATED_KEPT_MS),
                )?;
                connection.execute(
                    "INSERT INTO agent_token (\"hash\", \"connection_id\", \"kind\", \
                     \"created_at\", \"expires_at\") VALUES (?1, ?2, 'access', ?3, ?4)",
                    (hash, family, now, expires_at),
                )?;
                Ok(())
            })
            .await
            .map_err(failed)
    }

    async fn access_token(&self, token_hash: &str) -> Result<Option<(String, i64)>, StoreError> {
        let hash = token_hash.to_string();
        self.database
            .read(move |connection| {
                connection
                    .query_row(
                        "SELECT \"connection_id\", \"expires_at\" FROM agent_token \
                         WHERE \"hash\" = ?1 AND \"kind\" = 'access'",
                        [hash],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()
            })
            .await
            .map_err(failed)
    }
}
