use serde::Serialize;

/// What an agent is told once its request is with its person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentAccessAskedResponse {
    pub status: &'static str,
    /// Shown here and on the approval page, so the person can tell this
    /// request from one they never made.
    pub code: Option<String>,
    pub approve_at: Option<String>,
    pub waits_seconds: Option<i64>,
    pub say: String,
}
