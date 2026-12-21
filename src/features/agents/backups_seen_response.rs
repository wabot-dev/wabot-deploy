use serde::Serialize;

/// The node's own backups: where they go, when, and how the last went.
/// **Never the credentials of where they go.**
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupsSeenResponse {
    /// `None` is the node's own disk, which protects against nothing that
    /// happens to that disk.
    pub destination: Option<String>,
    /// `off`, `daily` or `weekly`.
    pub cadence: &'static str,
    pub hour_utc: u8,
    /// For a weekly plan: 0 is Monday.
    pub weekday: u8,
    pub keep_days: i64,
    pub running_now: bool,
    pub last_tried_seconds_ago: Option<i64>,
    pub last_good_seconds_ago: Option<i64>,
    pub last_good_held: Option<String>,
    /// Why the last one failed, in the words of whatever refused it.
    pub last_error: Option<String>,
}
