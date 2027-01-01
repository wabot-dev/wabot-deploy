//! What an agent can always call, whatever it holds: who it is acting
//! for, what it could reach, and asking for it.

use std::sync::Arc;

use wabot::prelude::*;
use wabot_feature_mcp::{Confirmation, McpRequestContext};

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::features::agents::agent_reach_response::AgentReachResponse;
use crate::features::agents::request_agent_access_request::RequestAgentAccessRequest;
use crate::features::agents::{
    agent_awaits_an_answer, agent_request_access, agent_see_what_it_may_reach,
    agent_withdraws_what_it_asked,
};
use crate::shell::state::ConsoleState;

/// How long a call is held open for a person who was sent to the page.
/// Under what a client waits for a tool before it gives up on it, and
/// long enough for a passkey: the request itself waits five minutes, and
/// asking again goes on waiting for the same one.
pub(crate) fn patience() -> std::time::Duration {
    match cfg!(test) {
        true => std::time::Duration::from_millis(1200),
        false => std::time::Duration::from_secs(100),
    }
}

/// A request that is with its person, and the client asked to take them
/// to its page when it can (`docs/mcp.md`, "Asking and approving").
///
/// **Nothing the client answers is the approval.** Its person agreeing
/// to open the page is only that; what was decided is read off the
/// request afterwards, where a passkey wrote it.
pub(crate) async fn sent_to_its_page(
    state: &ConsoleState,
    agent: &Agent,
    request: &McpRequestContext,
    asked: AgentAccessAskedResponse,
) -> Result<AgentAccessAskedResponse, String> {
    let Some(page) = asked.approve_at.clone() else {
        return Ok(asked);
    };
    if !asked.waiting {
        return agent_awaits_an_answer::run(
            &state.database,
            agent,
            asked,
            std::time::Duration::ZERO,
        )
        .await;
    }
    match request.send_to_a_page(&page, &asked.beside_the_page) {
        Confirmation::Unsupported | Confirmation::Asked => Ok(asked),
        Confirmation::Declined => {
            agent_withdraws_what_it_asked::run(&state.database, agent, &asked).await
        }
        Confirmation::Accepted => {
            agent_awaits_an_answer::run(&state.database, agent, asked, patience()).await
        }
    }
}

#[injectable]
pub struct AccessTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

#[tools]
impl AccessTools {
    #[tool("Say who you are acting for on this wabot-deploy console, which projects are open to agents, what you hold on each and until when. Call this first.")]
    async fn whoami(&self) -> Result<AgentReachResponse, String> {
        agent_see_what_it_may_reach::run(&self.state.database, &self.agent).await
    }

    #[tool("Ask the person you act for to grant you a level on one project: \"queries\" to read it, \"control\" to deploy and change its services. They approve it in the console with their passkey, never in the chat, and it ends on its own. A client that can is asked to open that page for them, and this then waits for their answer and says what it was; otherwise it answers with the page and a code to tell them.")]
    async fn request_access(
        &self,
        args: RequestAgentAccessRequest,
    ) -> Result<AgentAccessAskedResponse, String> {
        let asked = agent_request_access::run(&self.state.database, &self.agent, &args).await?;
        sent_to_its_page(&self.state, &self.agent, &self.request, asked).await
    }
}
