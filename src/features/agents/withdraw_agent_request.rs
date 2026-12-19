#[derive(Debug, Clone, Default)]
pub struct WithdrawAgentRequest {
    pub connection_id: String,
    pub address: Option<String>,
}
