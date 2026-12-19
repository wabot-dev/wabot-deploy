//! Agents over the Model Context Protocol (`docs/mcp.md`): what the
//! authorization server keeps, the connections people agreed to, and what
//! each was granted and until when.

pub mod connecting;
pub mod connections;
pub mod door;
pub mod frontier;
pub mod grants;
pub mod knocks;
pub mod store;

use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;
use wabot_addon_mcp_oauth::{AuthorizationServer, Lifetimes};

/// A connection nobody uses for this long is over, as a trusted device
/// is.
const IDLE_SECONDS: i64 = 90 * 24 * 60 * 60;

/// Where the endpoint is, on every name the console answers at.
pub const PATH: &str = "/mcp";

/// The authorization server every door shares.
///
/// A client that names itself by a URL has that URL fetched by this node,
/// which sits on the overlay and on every project's bridge. The addon
/// refuses private ranges, which those are; this adds the machine's own
/// public addresses, because a request from the machine itself is let in
/// through every allowlist.
pub fn authorization_server(database: Arc<SqliteDatabase>) -> AuthorizationServer {
    let server =
        AuthorizationServer::new(Arc::new(store::AgentStore::new(database))).lifetimes(Lifetimes {
            refresh_idle: IDLE_SECONDS,
            ..Lifetimes::default()
        });
    // A test does not touch the machine, and a name looked up and dialled
    // is the internet.
    if cfg!(test) {
        return server.without_fetching();
    }
    server.fetcher(Arc::new(wabot_addon_mcp_oauth::HttpsFetcher::refusing(
        crate::infra::edge::routes::is_this_machine,
    )))
}

/// The issuer and the resource for a request that arrived at `host`.
pub fn issuer(host: &str) -> String {
    format!("https://{host}")
}

pub fn resource(host: &str) -> String {
    format!("https://{host}{PATH}")
}
