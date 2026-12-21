//! Whether this node answers agents at all, and what one may hold on the
//! node itself. The machine's own, so only the machine's console has
//! these doors.

use std::sync::Arc;

use wabot::prelude::*;
use wabot::rest::axum::extract::Request;
use wabot::rest::axum::response::Response;
use wabot::rest::RestResult;

use crate::features::agents::set_agents_door_request::SetAgentsDoorRequest;
use crate::features::agents::set_node_agents_request::SetNodeAgentsRequest;
use crate::features::agents::{node_user_set_agents_door, node_user_set_node_agents};
use crate::shell::auth::*;
use crate::shell::state::ConsoleState;

#[injectable]
pub struct AgentsDoorRestController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[rest_controller("/")]
impl AgentsDoorRestController {
    #[post("/node/agents")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn set(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        let here = local_path(field(&form, "from"))
            .unwrap_or("/node")
            .to_string();
        let asked = SetAgentsDoorRequest {
            enabled: form.contains_key("agents"),
        };
        let set = node_user_set_agents_door::run(&self.state.database, &account, asked).await;
        Ok(match set {
            Ok(()) => see_other(&here),
            Err(reason) => back_with_error(&here, &reason),
        })
    }

    /// What an agent may hold on the node itself. Whether the passkey was
    /// given is read here and judged by the use case, which knows whether
    /// this opens the node further or shuts it.
    #[post("/node/agents/node")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn set_node(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let browser = browser(&request);
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        let here = local_path(field(&form, "from"))
            .unwrap_or("/node")
            .to_string();
        let asked = SetNodeAgentsRequest {
            ceiling: field(&form, "agents").to_string(),
            proven: proven(&self.state, &self.auth, &browser, &form)
                .await
                .is_ok(),
        };
        let set = node_user_set_node_agents::run(&self.state.database, &account, &asked).await;
        Ok(match set {
            Ok(()) => see_other(&here),
            Err(reason) => back_with_error(&here.replace("#agents-node", ""), &reason),
        })
    }
}
