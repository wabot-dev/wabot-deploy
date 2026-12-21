use crate::domain::values::agents_level::AgentLevel;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAccessApprovedResponse {
    pub client_name: String,
    /// `None` when what was given is on the node itself.
    pub project_slug: Option<String>,
    pub level: AgentLevel,
    pub until: i64,
}
