//! What an agent can always call, whatever it holds: who it is acting
//! for, what it could reach, and asking for it.

use std::sync::Arc;

use wabot::prelude::*;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::features::agents::agent_reach_response::AgentReachResponse;
use crate::features::agents::request_agent_access_request::RequestAgentAccessRequest;
use crate::features::agents::{agent_request_access, agent_see_what_it_may_reach};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct AccessTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
}

#[tools]
impl AccessTools {
    #[tool("Say who you are acting for on this wabot-deploy console, which projects are open to agents, what you hold on each and until when. Call this first.")]
    async fn whoami(&self) -> Result<AgentReachResponse, String> {
        agent_see_what_it_may_reach::run(&self.state.database, &self.agent).await
    }

    #[tool("Ask the person you act for to grant you a level on one project: \"queries\" to read it, \"control\" to deploy and change its services. They approve it in the console with their passkey, never in the chat, and it ends on its own. Answers with a code to tell them.")]
    async fn request_access(
        &self,
        args: RequestAgentAccessRequest,
    ) -> Result<AgentAccessAskedResponse, String> {
        agent_request_access::run(&self.state.database, &self.agent, &args).await
    }
}
