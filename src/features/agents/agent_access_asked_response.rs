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
    /// The request, for the door to wait on or take back. Not said: it
    /// is in the page's address already.
    #[serde(skip)]
    pub request: Option<String>,
    /// Whether it is still with its person. One they already answered
    /// has no page to send anybody to.
    #[serde(skip)]
    pub waiting: bool,
    /// What the person reads beside the page's address when their client
    /// sends them to it. The same words for as long as the request
    /// waits, because their agreement is to this page and these words.
    #[serde(skip)]
    pub beside_the_page: String,
}
