use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// A managed database or a store to bring back from a backup, into a copy
/// beside it.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct RestoreCopyRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The database's or the store's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description(
        "The moment to reach, in UTC: 2026-08-16 14:32. Left out, as late as the backups go."
    )]
    #[max_length(40)]
    pub at: Option<String>,
    #[description("What to call the copy. Left out, the original's name with -restored.")]
    #[max_length(60)]
    pub into: Option<String>,
    #[description("For a store: the hostname the copy answers at. Left out, one is derived.")]
    #[max_length(253)]
    pub hostname: Option<String>,
}
