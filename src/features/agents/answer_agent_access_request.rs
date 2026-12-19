/// A person's answer to what an agent asked for on a project.
#[derive(Debug, Clone, Default)]
pub struct AnswerAgentAccessRequest {
    pub grant_id: String,
    /// What is given, by its word. May be less than was asked.
    pub level: String,
    /// For how long, in hours, from the list its level offers.
    pub hours: i64,
    pub address: Option<String>,
}
