use serde::Serialize;

/// Who an agent is acting for and what it can name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AgentReachResponse {
    pub agent: String,
    pub acting_for: String,
    pub console: String,
    /// What it may hold on the node itself. Absent at an organisation's
    /// console, for anybody's agent but an administrator's, and while the
    /// node is closed to agents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<NodeStanding>,
    pub projects: Vec<Reachable>,
    pub how: &'static str,
}

/// The node itself: its machine, its network and its organisations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeStanding {
    /// The most that can be granted on it.
    pub may_hold: &'static str,
    pub holds: Option<&'static str>,
    pub ends_in_seconds: Option<i64>,
    pub last_request: Option<&'static str>,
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
