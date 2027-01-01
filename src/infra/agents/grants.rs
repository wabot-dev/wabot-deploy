//! What an agent asked for, on a project or on the node itself, and what
//! a person gave it.

use wabot::sqlite::rusqlite::{OptionalExtension, Row};
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::{Grant, GrantStatus};
use crate::domain::errors::PlatformResult;
use crate::domain::values::agents_level::AgentLevel;
use crate::infra::clock::now_ms;

/// How long a request waits for its person, as a device's does.
pub const ASKING_MS: i64 = 5 * 60_000;

/// Letters nobody mistakes for one another when reading them off one
/// screen to compare with another.
const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";

fn code() -> String {
    wabot::prelude::password::generate(4)
        .bytes()
        .map(|byte| LETTERS[byte as usize % LETTERS.len()] as char)
        .collect()
}

/// What Activity calls a grant that is on no project.
pub const THE_NODE: &str = "this node";

/// A grant with the names a page shows beside it. One on the node itself
/// has no project to name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub grant: Grant,
    pub account_id: String,
    pub username: String,
    pub client_name: String,
    pub project_name: Option<String>,
    pub project_slug: Option<String>,
}

impl Shown {
    /// What it is on, as Activity writes it.
    pub fn on(&self) -> &str {
        self.project_name.as_deref().unwrap_or(THE_NODE)
    }
}

const COLUMNS: &str = "g.\"id\", g.\"connection_id\", g.\"project_id\", g.\"asked\", g.\"level\", \
     g.\"reason\", g.\"code\", g.\"status\", g.\"created_at\", g.\"expires_at\"";

const SHOWN: &str = "a.\"id\", a.\"username\", c.\"client_name\", p.\"name\", p.\"slug\"";

const JOINED: &str = "agent_grant g \
     JOIN agent_connection c ON c.\"id\" = g.\"connection_id\" \
     JOIN account a ON a.\"id\" = c.\"account_id\" \
     LEFT JOIN project p ON p.\"id\" = g.\"project_id\"";

fn decode(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Grant> {
    let asked: String = row.get(3)?;
    let level: Option<String> = row.get(4)?;
    let status: String = row.get(7)?;
    Ok(Grant {
        id: row.get(0)?,
        connection_id: row.get(1)?,
        project_id: row.get(2)?,
        // A level this version does not know asks for the least there is.
        asked: AgentLevel::parse(&asked).unwrap_or(AgentLevel::Queries),
        level: level.as_deref().and_then(AgentLevel::parse),
        reason: row.get(5)?,
        code: row.get(6)?,
        status: GrantStatus::parse(&status),
        created_at: row.get(8)?,
        expires_at: row.get(9)?,
    })
}

fn shown(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Shown> {
    Ok(Shown {
        grant: decode(row)?,
        account_id: row.get(10)?,
        username: row.get(11)?,
        client_name: row.get(12)?,
        project_name: row.get(13)?,
        project_slug: row.get(14)?,
    })
}

/// Open a request, closing whatever this connection still had pending:
/// one at a time is what keeps a person from being asked about a crowd.
///
/// **The same request asked again is the one already waiting**, with the
/// code and the page it had. A client that sends its person to the page
/// calls a second time once they agreed to open it, and a request made
/// anew by that call would be one with another code than the page they
/// are looking at.
///
/// **And one they refused stays refused for as long as it would have
/// waited.** That second call arrives after they answered, and made
/// anew it would put in front of them, again, what they had just said
/// no to. Asked again for another reason, it is another request.
pub async fn ask(
    database: &SqliteDatabase,
    connection_id: &str,
    project_id: Option<&str>,
    asked: AgentLevel,
    reason: &str,
) -> PlatformResult<Grant> {
    let now = now_ms();
    if let Some(waiting) = latest(database, connection_id, project_id)
        .await?
        .filter(|held| held.asked == asked && held.reason == reason)
        .filter(|held| match held.status {
            GrantStatus::Pending => held.expires_at > now,
            GrantStatus::Refused => held.created_at + ASKING_MS > now,
            GrantStatus::Approved | GrantStatus::Withdrawn => false,
        })
    {
        return Ok(waiting);
    }
    let grant = Grant {
        id: format!("agr-{}", wabot::prelude::password::generate(16)),
        connection_id: connection_id.to_string(),
        project_id: project_id.map(str::to_string),
        asked,
        level: None,
        reason: reason.to_string(),
        code: code(),
        status: GrantStatus::Pending,
        created_at: now,
        expires_at: now + ASKING_MS,
    };
    let row = grant.clone();
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE agent_grant SET \"status\" = 'withdrawn', \"answered_at\" = ?2 \
                 WHERE \"connection_id\" = ?1 AND \"status\" = 'pending'",
                (&row.connection_id, now),
            )?;
            connection.execute(
                "INSERT INTO agent_grant (\"id\", \"connection_id\", \"project_id\", \"asked\", \
                 \"reason\", \"code\", \"status\", \"created_at\", \"expires_at\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8)",
                (
                    &row.id,
                    &row.connection_id,
                    &row.project_id,
                    row.asked.as_str(),
                    &row.reason,
                    &row.code,
                    row.created_at,
                    row.expires_at,
                ),
            )?;
            Ok(())
        })
        .await?;
    Ok(grant)
}

/// The requests waiting for this account's answer, oldest first.
pub async fn waiting_for(
    database: &SqliteDatabase,
    account_id: &str,
) -> PlatformResult<Vec<Shown>> {
    let account = account_id.to_string();
    database
        .read(move |connection| {
            connection
                .prepare(&format!(
                    "SELECT {COLUMNS}, {SHOWN} FROM {JOINED} \
                     WHERE c.\"account_id\" = ?1 AND c.\"revoked_at\" IS NULL \
                     AND g.\"status\" = 'pending' AND g.\"expires_at\" > ?2 \
                     ORDER BY g.\"created_at\" ASC"
                ))?
                .query_map((account, now_ms()), shown)?
                .collect()
        })
        .await
        .map_err(Into::into)
}

/// One grant, whatever became of it, with its names.
pub async fn find(database: &SqliteDatabase, id: &str) -> PlatformResult<Option<Shown>> {
    let id = id.to_string();
    database
        .read(move |connection| {
            connection
                .query_row(
                    &format!("SELECT {COLUMNS}, {SHOWN} FROM {JOINED} WHERE g.\"id\" = ?1"),
                    [id],
                    shown,
                )
                .optional()
        })
        .await
        .map_err(Into::into)
}

/// Give a waiting request `level` until `until`, **if it is still
/// waiting**, and say whether it was. Whatever the same connection held
/// on the same project before is replaced by it.
pub async fn approve(
    database: &SqliteDatabase,
    id: &str,
    level: AgentLevel,
    until: i64,
) -> PlatformResult<bool> {
    let id = id.to_string();
    database
        .write(move |connection| {
            let now = now_ms();
            let approved = connection.execute(
                "UPDATE agent_grant SET \"status\" = 'approved', \"level\" = ?2, \
                 \"answered_at\" = ?3, \"expires_at\" = ?4 \
                 WHERE \"id\" = ?1 AND \"status\" = 'pending' AND \"expires_at\" > ?3",
                (&id, level.as_str(), now, until),
            )?;
            if approved > 0 {
                connection.execute(
                    "UPDATE agent_grant SET \"status\" = 'withdrawn', \"answered_at\" = ?2 \
                     WHERE \"status\" = 'approved' AND \"id\" != ?1 \
                     AND \"connection_id\" = \
                         (SELECT \"connection_id\" FROM agent_grant WHERE \"id\" = ?1) \
                     AND \"project_id\" IS \
                         (SELECT \"project_id\" FROM agent_grant WHERE \"id\" = ?1)",
                    (&id, now),
                )?;
            }
            Ok(approved > 0)
        })
        .await
        .map_err(Into::into)
}

pub async fn refuse(database: &SqliteDatabase, id: &str) -> PlatformResult<bool> {
    close(database, id, "pending", "refused").await
}

pub async fn withdraw(database: &SqliteDatabase, id: &str) -> PlatformResult<bool> {
    close(database, id, "approved", "withdrawn").await
}

/// A request nobody answered, taken back by whoever made it.
pub async fn take_back(database: &SqliteDatabase, id: &str) -> PlatformResult<bool> {
    close(database, id, "pending", "withdrawn").await
}

async fn close(
    database: &SqliteDatabase,
    id: &str,
    from: &'static str,
    to: &'static str,
) -> PlatformResult<bool> {
    let id = id.to_string();
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE agent_grant SET \"status\" = ?3, \"answered_at\" = ?4 \
                 WHERE \"id\" = ?1 AND \"status\" = ?2",
                (id, from, to, now_ms()),
            )
        })
        .await
        .map(|changed| changed > 0)
        .map_err(Into::into)
}

/// What a connection was last told about a project, or about the node
/// when there is none: the request it has waiting, the grant it holds, or
/// how the last one ended.
pub async fn latest(
    database: &SqliteDatabase,
    connection_id: &str,
    project_id: Option<&str>,
) -> PlatformResult<Option<Grant>> {
    let (connection_id, project_id) = (connection_id.to_string(), project_id.map(str::to_string));
    database
        .read(move |connection| {
            connection
                .query_row(
                    &format!(
                        "SELECT {COLUMNS} FROM agent_grant g \
                         WHERE g.\"connection_id\" = ?1 AND g.\"project_id\" IS ?2 \
                         ORDER BY g.\"created_at\" DESC, g.\"rowid\" DESC LIMIT 1"
                    ),
                    (connection_id, project_id),
                    decode,
                )
                .optional()
        })
        .await
        .map_err(Into::into)
}

/// What a connection holds right now on a project, or on the node when
/// there is none.
pub async fn given(
    database: &SqliteDatabase,
    connection_id: &str,
    project_id: Option<&str>,
) -> PlatformResult<Option<AgentLevel>> {
    let (connection_id, project_id) = (connection_id.to_string(), project_id.map(str::to_string));
    let level: Option<String> = database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT \"level\" FROM agent_grant WHERE \"connection_id\" = ?1 \
                     AND \"project_id\" IS ?2 AND \"status\" = 'approved' AND \"expires_at\" > ?3 \
                     ORDER BY \"created_at\" DESC LIMIT 1",
                    (connection_id, project_id, now_ms()),
                    |row| row.get(0),
                )
                .optional()
        })
        .await?
        .flatten();
    Ok(level.as_deref().and_then(AgentLevel::parse))
}

/// Every grant that is live, of one account's agents.
pub async fn held_by(database: &SqliteDatabase, account_id: &str) -> PlatformResult<Vec<Shown>> {
    live(database, "c.\"account_id\"", account_id).await
}

/// Every grant that is live on one project, whoever's agent holds it.
pub async fn held_on(database: &SqliteDatabase, project_id: &str) -> PlatformResult<Vec<Shown>> {
    live(database, "g.\"project_id\"", project_id).await
}

/// Every grant that is live on the node itself.
pub async fn held_on_the_node(database: &SqliteDatabase) -> PlatformResult<Vec<Shown>> {
    database
        .read(move |connection| {
            connection
                .prepare(&format!(
                    "SELECT {COLUMNS}, {SHOWN} FROM {JOINED} \
                     WHERE g.\"project_id\" IS NULL AND c.\"revoked_at\" IS NULL \
                     AND g.\"status\" = 'approved' AND g.\"expires_at\" > ?1 \
                     ORDER BY g.\"expires_at\" ASC"
                ))?
                .query_map([now_ms()], shown)?
                .collect()
        })
        .await
        .map_err(Into::into)
}

/// End what was asked for and given on the node itself: what closing it
/// to agents does, for the reason closing a project does.
pub async fn withdraw_on_the_node(database: &SqliteDatabase) -> PlatformResult<usize> {
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE agent_grant SET \"status\" = 'withdrawn', \"answered_at\" = ?1 \
                 WHERE \"project_id\" IS NULL AND \"status\" IN ('pending', 'approved')",
                [now_ms()],
            )
        })
        .await
        .map_err(Into::into)
}

async fn live(
    database: &SqliteDatabase,
    column: &'static str,
    value: &str,
) -> PlatformResult<Vec<Shown>> {
    let value = value.to_string();
    database
        .read(move |connection| {
            connection
                .prepare(&format!(
                    "SELECT {COLUMNS}, {SHOWN} FROM {JOINED} \
                     WHERE {column} = ?1 AND c.\"revoked_at\" IS NULL \
                     AND g.\"status\" = 'approved' AND g.\"expires_at\" > ?2 \
                     ORDER BY g.\"expires_at\" ASC"
                ))?
                .query_map((value, now_ms()), shown)?
                .collect()
        })
        .await
        .map_err(Into::into)
}

/// End every live grant on a project: what lowering its ceiling to
/// nobody does, so that raising it again later revives nothing.
pub async fn withdraw_on(database: &SqliteDatabase, project_id: &str) -> PlatformResult<usize> {
    let project = project_id.to_string();
    database
        .write(move |connection| {
            connection.execute(
                "UPDATE agent_grant SET \"status\" = 'withdrawn', \"answered_at\" = ?2 \
                 WHERE \"project_id\" = ?1 AND \"status\" IN ('pending', 'approved')",
                (project, now_ms()),
            )
        })
        .await
        .map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_four_letters_nobody_misreads() {
        for _ in 0..200 {
            let code = code();
            assert_eq!(code.len(), 4, "{code}");
            assert!(code.bytes().all(|byte| LETTERS.contains(&byte)), "{code}");
        }
    }
}
