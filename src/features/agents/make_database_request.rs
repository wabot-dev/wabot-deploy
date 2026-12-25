use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// A managed database to make, born closed: who may connect to it is
/// `set_service_allowlist`'s, and an image of somebody's own is a
/// person's to say.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeDatabaseRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("What the database is called. Its slug is derived from it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub name: String,
    #[description("\"postgres\", \"mysql\" or \"valkey\".")]
    #[is_in("postgres", "mysql", "valkey")]
    pub engine: String,
    #[description("The major version, as the engine's images spell it. Left out, the one this node makes by default.")]
    #[max_length(20)]
    pub version: Option<String>,
    #[description("Its memory, one of the sizes on offer: 64MB, 128MB, 256MB, 512MB, 1GB, 2GB or 4GB. 256MB when left out.")]
    #[max_length(20)]
    pub memory: Option<String>,
    #[description("For Valkey only: \"store\" keeps what it holds, \"cache\" may lose it. A store when left out.")]
    #[is_in("store", "cache")]
    pub mode: Option<String>,
    #[description("The node its primary runs on, by name or id, for good: nothing moves a primary. Left out, this node.")]
    #[max_length(253)]
    pub on: Option<String>,
}
