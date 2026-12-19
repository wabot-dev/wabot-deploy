//! Where an agent's client sends its person: the authorization endpoint,
//! and the two answers of the page it leads to.

use std::collections::HashMap;
use std::sync::Arc;

use wabot::prelude::*;
use wabot::rest::axum::body::Body;
use wabot::rest::axum::extract::Request;
use wabot::rest::axum::http::{header, StatusCode};
use wabot::rest::axum::response::Response;
use wabot::rest::RestResult;
use wabot_addon_mcp_oauth::Started;

use crate::features::agents::connect_agent_command::said;
use crate::features::agents::connect_agent_request::ConnectAgentRequest;
use crate::features::agents::{
    node_user_connect_an_agent, node_user_refuse_an_agent, tenant_user_connect_an_agent,
    tenant_user_refuse_an_agent,
};
use crate::infra::agents::{self, connecting, door};
use crate::shell::auth::*;
use crate::shell::state::ConsoleState;

#[injectable]
pub struct AgentConnectRestController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
    asked: Arc<Asked>,
}

fn found(location: &str, cookie: Option<String>) -> Response {
    let mut response = Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, location)
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(cookie) = cookie {
        response = response.header(header::SET_COOKIE, cookie);
    }
    response
        .body(Body::empty())
        .expect("a constant response is well-formed")
}

fn page(request_id: &str) -> String {
    format!("/account/agents/connect/{request_id}")
}

impl AgentConnectRestController {
    fn answering(&self, request: &Request) -> (ConnectAgentRequest, String) {
        let request_id = segments(request.uri().path())
            .get(3)
            .map(|segment| segment.to_string())
            .unwrap_or_default();
        let asked = ConnectAgentRequest {
            browser: self.asked.connecting.as_ref().map(|held| held.binding()),
            address: browser(request).address,
            request_id: request_id.clone(),
        };
        (asked, request_id)
    }
}

#[rest_controller("/")]
impl AgentConnectRestController {
    /// `GET /oauth/authorize`: check what the client asked and send the
    /// browser to the page a person answers on. Nobody has to be signed
    /// in yet; the page asks.
    #[get("/oauth/authorize")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn authorize(&self, request: Request) -> RestResult<Response> {
        if !door::enabled(&self.state.database).await {
            return Ok(Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Body::empty())
                .expect("a constant response is well-formed"));
        }
        // A request to connect leaves a row whoever starts it, so an
        // address is counted here as it is at the token endpoint.
        let knocking = crate::infra::agents::knocks::Knock::Calling;
        if !self.state.knocks.admits(
            browser(&request)
                .address
                .and_then(|address| address.parse().ok()),
            knocking,
            crate::infra::clock::now_ms(),
        ) {
            return Ok(Response::builder()
                .status(StatusCode::TOO_MANY_REQUESTS)
                .body(Body::from(
                    "Too many requests from this address. Try again later.",
                ))
                .expect("a constant response is well-formed"));
        }
        let query: HashMap<String, String> =
            form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect();
        let host = &self.asked.host;
        let (secret, binding) = connecting::begin();
        let started = self
            .state
            .agents
            .start(
                &agents::issuer(host),
                &query,
                &[agents::resource(host)],
                Some(&binding),
            )
            .await;
        Ok(match started {
            Ok(Started::Consent { request }) => found(
                &page(&request),
                Some(connecting::set_cookie(&request, &secret)),
            ),
            Ok(Started::Redirect(back)) => found(&back, None),
            Ok(Started::Refused(error)) => back_with_error(&page("unknown"), said(error)),
            Err(error) => {
                tracing::error!(%error, "could not start an agent's request to connect");
                back_with_error(&page("unknown"), "the request could not be kept")
            }
        })
    }

    /// "Connect". A connection is a way in, so it asks for the passkey.
    #[post("/account/agents/connect/:id/approve")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn approve(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let (asked, request_id) = self.answering(&request);
        let browser = browser(&request);
        let form = match read_form(request).await {
            Ok(form) => form,
            Err(response) => return Ok(response),
        };
        if let Err(reason) = proven(&self.state, &self.auth, &browser, &form).await {
            return Ok(back_with_error(&page(&request_id), &reason));
        }
        let (database, server) = (&self.state.database, self.state.agents.as_ref());
        let connected = match account.tenant_id {
            Some(_) => tenant_user_connect_an_agent::run(database, server, &account, &asked).await,
            None => node_user_connect_an_agent::run(database, server, &account, &asked).await,
        };
        Ok(match connected {
            Ok(answered) => see_other_with_cookie(&answered.back, connecting::clear_cookie()),
            Err(reason) => back_with_error(&page(&request_id), &reason),
        })
    }

    #[post("/account/agents/connect/:id/refuse")]
    #[raw]
    #[middleware(SessionMiddleware)]
    async fn refuse(&self, request: Request) -> RestResult<Response> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(see_other("/sign-in"));
        };
        let (asked, request_id) = self.answering(&request);
        let server = self.state.agents.as_ref();
        let refused = match account.tenant_id {
            Some(_) => tenant_user_refuse_an_agent::run(server, &account, &asked).await,
            None => node_user_refuse_an_agent::run(server, &account, &asked).await,
        };
        Ok(match refused {
            Ok(answered) => see_other_with_cookie(&answered.back, connecting::clear_cookie()),
            Err(reason) => back_with_error(&page(&request_id), &reason),
        })
    }
}
