use serde::Serialize;

/// Who an agent is acting for and what it can name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentReachResponse {
    pub agent: String,
    pub acting_for: String,
    pub console: String,
    pub projects: Vec<Reachable>,
    pub how: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reachable {
    pub project: String,
    pub name: String,
    /// The most that can be granted here.
    pub may_hold: &'static str,
    pub holds: Option<&'static str>,
    /// When what is held ends, as seconds from now.
    pub ends_in_seconds: Option<i64>,
    /// What became of the last request, when it is not simply held.
    pub last_request: Option<&'static str>,
}
