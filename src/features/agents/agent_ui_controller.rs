//! The two pages an agent's asking lands on. Both belong to the session,
//! so both consoles serve them.

use std::sync::Arc;

use hypertext::prelude::*;
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::features::agents::agent_access_page::{self, AccessPage};
use crate::features::agents::agent_connect_page::{self, Asking, ConnectPage};
use crate::features::agents::connect_agent_command::said;
use crate::infra::agents::{door, frontier, grants};
use crate::infra::clock::now_ms;
use crate::shell::auth::{signed_in, verify_prompt, Asked, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct AskedQuery {
    pub id: String,
    pub error: Option<String>,
}

#[injectable]
pub struct AgentUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
    asked: Arc<Asked>,
}

#[ui_controller("/", app)]
impl AgentUiController {
    #[view("/account/agents/connect/:id")]
    #[middleware(SessionMiddleware)]
    async fn connect(&self, query: AskedQuery) -> UiResult<ViewOutcome> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(Redirect::found("/sign-in").into());
        };
        if !door::enabled(&self.state.database).await {
            return Ok(Redirect::found("/account").into());
        }
        let browser = self.asked.connecting.as_ref().map(|held| held.binding());
        let pending = self
            .state
            .agents
            .pending(&query.id, browser.as_deref())
            .await;
        let verify = match &pending {
            Ok(_) => verify_prompt(&self.state, &self.auth, &self.asked.host).await,
            Err(_) => None,
        };
        let refusal = pending.as_ref().err().map(|error| said(error.clone()));

        layout::head("Your account");
        let page = ConnectPage {
            asking: pending.as_ref().ok().map(|pending| Asking {
                request_id: &pending.id,
                name: pending.client.name.as_deref(),
                redirect_host: &pending.redirect_host,
                console: &self.asked.host,
            }),
            verify: verify.as_ref(),
            error: query.error.as_deref().or(refusal),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            agent_connect_page::render(&page).render().into_inner()
        });
        let path = format!("/account/agents/connect/{}", query.id);
        let frame = Frame::load(&self.state.database, &account, Section::Account, path).await;
        Ok(frame.render(body).into_view().into())
    }

    #[view("/account/agents/requests/:id")]
    #[middleware(SessionMiddleware)]
    async fn access(&self, query: AskedQuery) -> UiResult<ViewOutcome> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(Redirect::found("/sign-in").into());
        };
        let database = &self.state.database;
        let asked = grants::find(database, &query.id)
            .await?
            .filter(|shown| shown.account_id == account.id && shown.grant.is_waiting(now_ms()));
        let most = match &asked {
            Some(shown) => frontier::most(database, &account, shown.grant.project_id.as_deref())
                .await?
                .map(|most| most.min(shown.grant.asked)),
            None => None,
        };
        let verify = match most {
            Some(_) => verify_prompt(&self.state, &self.auth, &self.asked.host).await,
            None => None,
        };
        let owns = match asked
            .as_ref()
            .and_then(|shown| shown.grant.project_id.as_deref())
        {
            Some(project_id) => {
                crate::infra::repositories::access::of(database, &account, project_id)
                    .await?
                    .may_administer()
            }
            None => false,
        };

        layout::head("Your account");
        let page = AccessPage {
            asked: asked.as_ref(),
            most,
            owns,
            verify: verify.as_ref(),
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            agent_access_page::render(&page).render().into_inner()
        });
        let path = format!("/account/agents/requests/{}", query.id);
        let frame = Frame::load(database, &account, Section::Account, path).await;
        Ok(frame.render(body).into_view().into())
    }
}
