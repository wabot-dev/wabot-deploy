use wabot_addon_mcp_oauth::AuthorizationServer;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::features::agents::agent_answered_response::AgentAnsweredResponse;
use crate::features::agents::connect_agent_request::ConnectAgentRequest;
use crate::features::agents::refuse_agent_command::RefuseAgent;

pub async fn run(
    server: &AuthorizationServer,
    account: &Account,
    asked: &ConnectAgentRequest,
) -> Result<AgentAnsweredResponse, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that account is not this console's".into());
    }
    RefuseAgent { asked }.run(server).await
}
