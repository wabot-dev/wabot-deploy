//! Whether this node answers agents at all.
//!
//! **Off until somebody turns it on**, as `dns` is: the endpoint and the
//! registration it brings are a surface, and a node that never wanted
//! agents should not carry it.

use wabot::sqlite::{SqliteDatabase, SqliteResult};

use crate::domain::values::agents_level::{ceiling_word, AgentLevel};
use crate::infra::node::settings::{read, write};

const ENABLED: &str = "agents.enabled";
const NODE: &str = "agents.node";

pub async fn enabled(database: &SqliteDatabase) -> bool {
    matches!(read(database, ENABLED).await, Ok(Some(value)) if value == "on")
}

pub async fn set_enabled(database: &SqliteDatabase, on: bool) -> SqliteResult<()> {
    write(database, ENABLED, if on { "on" } else { "off" }).await
}

/// The most an agent may hold on the node itself: the machine, its
/// network and its organisations, which are in no project. **Nobody,
/// until an administrator says otherwise**, as a project is born closed:
/// turning the door on lets agents ask about projects, and says nothing
/// about the machine they run on.
pub async fn node_ceiling(database: &SqliteDatabase) -> Option<AgentLevel> {
    match read(database, NODE).await {
        Ok(Some(word)) => AgentLevel::parse(&word),
        _ => None,
    }
}

pub async fn set_node_ceiling(
    database: &SqliteDatabase,
    ceiling: Option<AgentLevel>,
) -> SqliteResult<()> {
    write(database, NODE, ceiling_word(ceiling)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_node_itself_is_closed_to_agents_until_somebody_opens_it() {
        let database = crate::infra::db::open_in_memory().await.unwrap();
        assert_eq!(node_ceiling(&database).await, None);
        set_node_ceiling(&database, Some(AgentLevel::Control))
            .await
            .unwrap();
        assert_eq!(node_ceiling(&database).await, Some(AgentLevel::Control));
        set_node_ceiling(&database, None).await.unwrap();
        assert_eq!(node_ceiling(&database).await, None);
    }

    #[tokio::test]
    async fn the_door_is_closed_until_somebody_opens_it() {
        let database = crate::infra::db::open_in_memory().await.unwrap();
        assert!(!enabled(&database).await);
        set_enabled(&database, true).await.unwrap();
        assert!(enabled(&database).await);
        set_enabled(&database, false).await.unwrap();
        assert!(!enabled(&database).await);
    }
}
