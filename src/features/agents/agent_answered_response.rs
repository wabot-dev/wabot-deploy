/// Where the browser goes once the person has answered: back to the
/// client, with a code or with the refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentAnsweredResponse {
    pub back: String,
}
