//! Whether this node answers agents at all, and who may knock.
//!
//! **Off until somebody turns it on**, as `dns` is: the endpoint and the
//! registration it brings are a surface, and a node that never wanted
//! agents should not carry it.

use ipnet::IpNet;
use wabot::sqlite::{SqliteDatabase, SqliteResult};

use crate::infra::node::settings::{read, write};

const ENABLED: &str = "agents.enabled";
const ANTHROPIC: &str = "agents.admit_anthropic";

pub async fn enabled(database: &SqliteDatabase) -> bool {
    matches!(read(database, ENABLED).await, Ok(Some(value)) if value == "on")
}

pub async fn set_enabled(database: &SqliteDatabase, on: bool) -> SqliteResult<()> {
    write(database, ENABLED, if on { "on" } else { "off" }).await
}

/// What Anthropic sends requests from, as its documentation lists them
/// (`platform.claude.com/docs/en/api/ip-addresses`, read 2026-12-18).
/// claude.ai connects from these and not from its person's address, so a
/// console closed to an office is closed to it.
///
/// **Every customer of Anthropic shares them.** Letting them in says a
/// request came through Anthropic, never from whom: what decides is still
/// the token and the grant. And nothing publishes the list for a program
/// to read, so it is written here and changes with a release.
pub const ANTHROPIC_RANGES: [&str; 2] = ["160.79.104.0/21", "153.61.208.0/20"];

pub async fn admits_anthropic(database: &SqliteDatabase) -> bool {
    matches!(read(database, ANTHROPIC).await, Ok(Some(value)) if value == "on")
}

pub async fn set_admits_anthropic(database: &SqliteDatabase, on: bool) -> SqliteResult<()> {
    write(database, ANTHROPIC, if on { "on" } else { "off" }).await
}

/// Who the agents' paths let in beyond the list of the console they are
/// on. Nobody, unless the operator said Anthropic.
pub async fn also_admitted(database: &SqliteDatabase) -> Vec<IpNet> {
    match admits_anthropic(database).await {
        true => ANTHROPIC_RANGES
            .iter()
            .filter_map(|range| range.parse().ok())
            .collect(),
        false => Vec::new(),
    }
}

/// The paths a client calls on its own: the endpoint, and what it reads
/// and posts to get a token. **Not `/oauth/authorize`**, which a person's
/// browser opens and which is the console's like any other page.
pub fn is_agents_path(path: &str) -> bool {
    let under = |prefix: &str| {
        path == prefix
            || path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    };
    under(super::PATH)
        || under("/oauth/token")
        || under("/oauth/register")
        || under("/oauth/revoke")
        || under("/.well-known/oauth-authorization-server")
        || under("/.well-known/oauth-protected-resource")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_door_is_closed_until_somebody_opens_it() {
        let database = crate::infra::db::open_in_memory().await.unwrap();
        assert!(!enabled(&database).await);
        set_enabled(&database, true).await.unwrap();
        assert!(enabled(&database).await);
        set_enabled(&database, false).await.unwrap();
        assert!(!enabled(&database).await);
    }

    #[tokio::test]
    async fn anthropic_is_let_in_only_when_somebody_said_so() {
        let database = crate::infra::db::open_in_memory().await.unwrap();
        assert!(also_admitted(&database).await.is_empty());
        set_admits_anthropic(&database, true).await.unwrap();
        let admitted = also_admitted(&database).await;
        assert_eq!(admitted.len(), ANTHROPIC_RANGES.len());
        let from_anthropic: std::net::IpAddr = "160.79.106.10".parse().unwrap();
        let from_elsewhere: std::net::IpAddr = "203.0.113.9".parse().unwrap();
        assert!(admitted.iter().any(|range| range.contains(&from_anthropic)));
        assert!(!admitted.iter().any(|range| range.contains(&from_elsewhere)));
    }

    #[test]
    fn what_a_client_calls_is_the_agents_and_what_a_person_opens_is_not() {
        for path in [
            "/mcp",
            "/oauth/token",
            "/oauth/register",
            "/oauth/revoke",
            "/.well-known/oauth-authorization-server",
            "/.well-known/oauth-protected-resource/mcp",
        ] {
            assert!(is_agents_path(path), "{path}");
        }
        for path in [
            "/",
            "/oauth/authorize",
            "/account/agents",
            "/mcpx",
            "/projects/mcp",
            "/oauth",
            "/v2/mcp",
        ] {
            assert!(!is_agents_path(path), "{path}");
        }
    }
}
