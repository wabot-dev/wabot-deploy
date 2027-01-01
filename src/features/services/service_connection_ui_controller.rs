use std::sync::Arc;

use hypertext::prelude::*;
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::features::services::new_service_connection_page::{self, NewConnectionPage, Offered};
use crate::features::services::service_settings_page::Tab;
use crate::infra::repositories::{access, databases, object_stores, services};
use crate::shell::auth::{signed_in, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct NewConnectionQuery {
    pub project: String,
    pub service: String,
    pub error: Option<String>,
}

#[injectable]
pub struct ServiceConnectionUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[ui_controller("/", app)]
impl ServiceConnectionUiController {
    #[view("/projects/:project/services/:service/connections/new")]
    #[middleware(SessionMiddleware)]
    async fn new_connection(&self, query: NewConnectionQuery) -> UiResult<ViewOutcome> {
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
        if !allowed.may_deploy() || !Tab::of(&service).contains(&Tab::Environment) {
            return Ok(Redirect::found(here).into());
        }

        let mut offered = Vec::new();
        for held in services::all(&self.state.database, Some(&project.id)).await? {
            if held.kind.is_store() {
                for bucket in object_stores::buckets(&self.state.database, &held.id).await? {
                    offered.push(Offered {
                        value: format!("{}/{}", held.slug, bucket.name),
                        label: format!("{} / {}", held.slug, bucket.name),
                    });
                }
            } else if let Some(row) = databases::of_service(&self.state.database, &held.id).await? {
                offered.push(Offered {
                    value: held.slug.clone(),
                    label: format!("{} · {}", held.slug, row.engine.label()),
                });
            }
        }

        layout::head("Connect");
        let back = format!(
            "{}#connections",
            Tab::Environment.path(&project.slug, &service.slug)
        );
        let action = format!("{here}/connections");
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("{here}/connections/new"),
        )
        .await;
        let page = NewConnectionPage {
            action: &action,
            back: &back,
            offered: &offered,
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            new_service_connection_page::render(&page)
                .render()
                .into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }
}
