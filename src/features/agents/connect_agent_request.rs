/// A person's answer to an agent that asked to connect.
#[derive(Debug, Clone, Default)]
pub struct ConnectAgentRequest {
    pub request_id: String,
    /// What ties the request to the browser that started it, as it is
    /// kept. A request started in another browser is not this one's to
    /// answer.
    pub browser: Option<String>,
    pub address: Option<String>,
}
