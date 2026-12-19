//! Whether this node answers agents at all.
//!
//! **Off until somebody turns it on**, as `dns` is: the endpoint and the
//! registration it brings are a surface, and a node that never wanted
//! agents should not carry it.

use wabot::sqlite::{SqliteDatabase, SqliteResult};

use crate::infra::node::settings::{read, write};

const ENABLED: &str = "agents.enabled";

pub async fn enabled(database: &SqliteDatabase) -> bool {
    matches!(read(database, ENABLED).await, Ok(Some(value)) if value == "on")
}

pub async fn set_enabled(database: &SqliteDatabase, on: bool) -> SqliteResult<()> {
    write(database, ENABLED, if on { "on" } else { "off" }).await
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
}
