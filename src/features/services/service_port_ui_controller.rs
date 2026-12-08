use std::sync::Arc;

use hypertext::prelude::*;
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::features::services::new_service_port_page::{self, Https, NewPortPage};
use crate::features::services::service_settings_page::Tab;
use crate::infra::deploy::dns;
use crate::infra::repositories::{access, services};
use crate::shell::auth::{signed_in, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct NewPortQuery {
    pub project: String,
    pub service: String,
    pub error: Option<String>,
}

#[injectable]
pub struct ServicePortUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[ui_controller("/", app)]
impl ServicePortUiController {
    #[view("/projects/:project/services/:service/ports/new")]
    #[middleware(SessionMiddleware)]
    async fn new_port(&self, query: NewPortQuery) -> UiResult<ViewOutcome> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(Redirect::found("/sign-in").into());
        };
        let Some((project, allowed)) =
            access::find_project(&self.state.database, &account, &query.project).await?
        else {
            return Ok(Redirect::found("/projects?error=no+such+project").into());
        };
        let Some(service) =
            services::in_project(&self.state.database, &project.id, &query.service).await?
        else {
            return Ok(Redirect::found(format!("/projects/{}", project.slug)).into());
        };
        let here = format!("/projects/{}/services/{}", project.slug, service.slug);
        if !allowed.may_deploy() || !Tab::of(&service).contains(&Tab::Network) {
            return Ok(Redirect::found(here).into());
        }

        let domain = crate::infra::node::settings::domain(&self.state.database).await;
        let suffix = crate::infra::repositories::project_domain::public_domain_for(
            &self.state.database,
            &project,
            domain.as_deref(),
        )
        .await;
        // The question the POST asks, so the form offers a hostname only
        // when the POST could accept one.
        let answered = !dns::references(&self.state.database)
            .await
            .unwrap_or_default()
            .is_empty();
        let https = match &suffix {
            Some(suffix) if answered => Https::Offered {
                suggested: dns::suggested_hostname(&service.slug, &project.slug, suffix),
                resolves: dns::wildcard_works(suffix).await,
            },
            _ if domain.is_some() => Https::EdgeOff,
            _ => Https::NoDomain,
        };

        layout::head("Add port");
        let back = Tab::Network.path(&project.slug, &service.slug);
        let action = format!("{here}/ports");
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("{here}/ports/new"),
        )
        .await;
        let page = NewPortPage {
            action: &action,
            back: &back,
            https: &https,
            admin: account.is_admin(),
            acme_off: !crate::infra::node::settings::acme_enabled(&self.state.database).await,
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            new_service_port_page::render(&page).render().into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }
}
