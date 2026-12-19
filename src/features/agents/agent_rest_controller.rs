//! What a person posts about their agents: withdrawing one, answering
//! what one asked for, taking back what one holds, and what a project
//! lets them hold.

use std::sync::Arc;

use wabot::prelude::*;
use wabot::rest::axum::extract::Request;
use wabot::rest::axum::response::Response;
use wabot::rest::RestResult;

use crate::features::agents::answer_agent_access_request::AnswerAgentAccessRequest;
use crate::features::agents::set_project_agents_request::SetProjectAgentsRequest;
use crate::features::agents::withdraw_agent_request::WithdrawAgentRequest;
use crate::features::agents::{
    node_user_approve_agent_access, node_user_refuse_agent_access, node_user_set_project_agents,
    node_user_withdraw_agent_access, node_user_withdraw_an_agent, tenant_user_approve_agent_access,
    tenant_user_refuse_agent_access, tenant_user_set_project_agents,
    tenant_user_withdraw_agent_access, tenant_user_withdraw_an_agent,
};
use crate::shell::auth::*;
use crate::shell::state::ConsoleState;

const AGENTS: &str = "/account/agents";

#[injectable]
pub struct AgentRestController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

fn nth(request: &Request, index: usize) -> String {
    segments(request.uri().path())
        .get(index)
        .map(|segment| segment.to_string())
        .unwrap_or_default()
}

#[rest_controller("/")]
impl AgentRestController {
    #[post("/account/agents/:id/withdraw")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn withdraw_an_agent(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let asked = WithdrawAgentRequest {
            connection_id: nth(&request, 2),
            address: browser(&request).address,
        };
        let database = &self.state.database;
        let withdrawn = match account.tenant_id {
            Some(_) => tenant_user_withdraw_an_agent::run(database, &account, &asked).await,
            None => node_user_withdraw_an_agent::run(database, &account, &asked).await,
        };
        Ok(match withdrawn {
            Ok(()) => see_other(AGENTS),
            Err(reason) => back_with_error(AGENTS, &reason),
        })
    }

    /// "Approve". Asks for the passkey: a touch on it is the only
    /// approval there is, and it is never given in the chat.
    #[post("/account/agents/requests/:id/approve")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn approve_access(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let (browser, grant_id) = (browser(&request), nth(&request, 3));
        let here = format!("{AGENTS}/requests/{grant_id}");
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        if let Err(reason) = proven(&self.state, &self.auth, &browser, &form).await {
            return Ok(back_with_error(&here, &reason));
        }
        let asked = AnswerAgentAccessRequest {
            grant_id,
            level: field(&form, "level").to_string(),
            hours: field(&form, "hours").parse().unwrap_or_default(),
            address: browser.address,
        };
        let database = &self.state.database;
        let approved = match account.tenant_id {
            Some(_) => tenant_user_approve_agent_access::run(database, &account, &asked).await,
            None => node_user_approve_agent_access::run(database, &account, &asked).await,
        };
        Ok(match approved {
            Ok(_) => see_other(AGENTS),
            Err(reason) => back_with_error(&here, &reason),
        })
    }

    #[post("/account/agents/requests/:id/refuse")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn refuse_access(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let asked = AnswerAgentAccessRequest {
            grant_id: nth(&request, 3),
            address: browser(&request).address,
            ..Default::default()
        };
        let database = &self.state.database;
        let refused = match account.tenant_id {
            Some(_) => tenant_user_refuse_agent_access::run(database, &account, &asked).await,
            None => node_user_refuse_agent_access::run(database, &account, &asked).await,
        };
        Ok(match refused {
            Ok(()) => see_other(AGENTS),
            Err(reason) => back_with_error(AGENTS, &reason),
        })
    }

    /// Take back what an agent holds. From Your account, or from the
    /// project it holds it on: the form says which it came from.
    #[post("/account/agents/grants/:id/withdraw")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn withdraw_access(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let asked = AnswerAgentAccessRequest {
            grant_id: nth(&request, 3),
            address: browser(&request).address,
            ..Default::default()
        };
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        let back = local_path(field(&form, "from"))
            .unwrap_or(AGENTS)
            .to_string();
        let database = &self.state.database;
        let withdrawn = match account.tenant_id {
            Some(_) => tenant_user_withdraw_agent_access::run(database, &account, &asked).await,
            None => node_user_withdraw_agent_access::run(database, &account, &asked).await,
        };
        Ok(match withdrawn {
            Ok(()) => see_other(&back),
            Err(reason) => back_with_error(&back, &reason),
        })
    }

    /// What a project lets agents hold. Whether the passkey was given is
    /// read here and judged by the use case, which knows whether this
    /// opens the project further or shuts it.
    #[post("/projects/:project/settings/agents")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn set_project_agents(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let (browser, project) = (browser(&request), nth(&request, 1));
        let here = format!("/projects/{project}/settings/agents");
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        let asked = SetProjectAgentsRequest {
            project,
            ceiling: field(&form, "agents").to_string(),
            proven: proven(&self.state, &self.auth, &browser, &form)
                .await
                .is_ok(),
        };
        let database = &self.state.database;
        let set = match account.tenant_id {
            Some(_) => tenant_user_set_project_agents::run(database, &account, &asked).await,
            None => node_user_set_project_agents::run(database, &account, &asked).await,
        };
        Ok(match set {
            Ok(()) => see_other(&here),
            Err(reason) => back_with_error(&here, &reason),
        })
    }
}
