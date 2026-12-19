use wabot_addon_mcp_oauth::AuthorizationServer;

use crate::features::agents::agent_answered_response::AgentAnsweredResponse;
use crate::features::agents::connect_agent_command::said;
use crate::features::agents::connect_agent_request::ConnectAgentRequest;

pub struct RefuseAgent<'a> {
    pub asked: &'a ConnectAgentRequest,
}

impl RefuseAgent<'_> {
    pub async fn run(&self, server: &AuthorizationServer) -> Result<AgentAnsweredResponse, String> {
        server
            .deny(&self.asked.request_id, self.asked.browser.as_deref())
            .await
            .map(|back| AgentAnsweredResponse { back })
            .map_err(|error| said(error).to_string())
    }
}
