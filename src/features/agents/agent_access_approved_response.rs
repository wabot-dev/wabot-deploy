use crate::domain::values::agents_level::AgentLevel;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAccessApprovedResponse {
    pub client_name: String,
    pub project_slug: String,
    pub level: AgentLevel,
    pub until: i64,
}
