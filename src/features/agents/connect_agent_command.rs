use wabot::sqlite::SqliteDatabase;
use wabot_addon_mcp_oauth::{AuthorizationServer, AuthorizeError};

use crate::domain::entities::account::Account;
use crate::domain::values::account_event::AccountEvent;
use crate::features::agents::agent_answered_response::AgentAnsweredResponse;
use crate::features::agents::connect_agent_request::ConnectAgentRequest;
use crate::infra::accounts::events;

/// What a refusal by the authorization server says to the person. The
/// client is never told: until it is known to be the one that asked,
/// there is nowhere safe to send an answer.
pub fn said(error: AuthorizeError) -> &'static str {
    match error {
        AuthorizeError::Expired => "that request expired — start again from the agent",
        AuthorizeError::Elsewhere => {
            "that request was started in another browser — open it there, or start again from the agent"
        }
        AuthorizeError::InvalidClient | AuthorizeError::InvalidRedirectUri => {
            "that agent is not one this console knows — start again from the agent"
        }
        AuthorizeError::InvalidRequest => "that request is closed",
        AuthorizeError::Store => "the request could not be read",
    }
}

/// "Connect": the agent may call as this person from now on. **It gives
/// nothing but asking** — what it may do on a project is granted there,
/// one project at a time.
pub struct ConnectAgent<'a> {
    pub account: &'a Account,
    pub asked: &'a ConnectAgentRequest,
}

impl ConnectAgent<'_> {
    pub async fn run(
        &self,
        database: &SqliteDatabase,
        server: &AuthorizationServer,
    ) -> Result<AgentAnsweredResponse, String> {
        let browser = self.asked.browser.as_deref();
        let pending = server
            .pending(&self.asked.request_id, browser)
            .await
            .map_err(said)?;
        let back = server
            .approve(&self.asked.request_id, browser, &self.account.id)
            .await
            .map_err(said)?;
        events::note(
            database,
            &self.account.id,
            AccountEvent::AgentConnected,
            pending
                .client
                .name
                .as_deref()
                .unwrap_or(&pending.redirect_host),
            self.asked.address.as_deref(),
            false,
        )
        .await;
        Ok(AgentAnsweredResponse { back })
    }
}
