use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// The plan as the form saves it, without what is not an agent's:
/// whether databases keep their write-ahead log stays as it is.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct PlanBackupsRequest {
    #[description("Where copies go: a path on the node, ssh://user@host/path, or s3://bucket/prefix. Left out, the node's own disk. The credentials of a bucket are typed by a person in the console.")]
    #[max_length(500)]
    pub destination: Option<String>,
    #[description("\"off\", \"daily\" or \"weekly\".")]
    #[is_in("off", "daily", "weekly")]
    pub cadence: String,
    #[description("The hour it runs, 0 to 23, in UTC. 3 when left out.")]
    #[max(23)]
    pub hour: Option<u32>,
    #[description("For a weekly plan, the day: 0 is Monday, 6 is Sunday.")]
    #[max(6)]
    pub weekday: Option<u32>,
    #[description("How many days a copy is kept. The node's default when left out.")]
    #[min(1)]
    #[max(3650)]
    pub keep_days: Option<u32>,
}
