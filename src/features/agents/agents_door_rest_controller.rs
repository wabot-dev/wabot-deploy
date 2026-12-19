//! Whether this node answers agents at all. The machine's own, so only
//! the machine's console has the door.

use std::sync::Arc;

use wabot::prelude::*;
use wabot::rest::axum::extract::Request;
use wabot::rest::axum::response::Response;
use wabot::rest::RestResult;

use crate::features::agents::node_user_set_agents_door;
use crate::features::agents::set_agents_door_request::SetAgentsDoorRequest;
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
            admit_anthropic: form.contains_key("anthropic"),
        };
        let set = node_user_set_agents_door::run(
            &self.state.database,
            &self.state.deployer,
            &account,
            asked,
        )
        .await;
        Ok(match set {
            Ok(()) => see_other(&here),
            Err(reason) => back_with_error(&here, &reason),
        })
    }
}
