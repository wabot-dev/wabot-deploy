use std::sync::Arc;

use hypertext::prelude::*;
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::features::services::new_service_volume_page::{self, NewVolumePage};
use crate::features::services::service_settings_page::Tab;
use crate::infra::repositories::{access, services};
use crate::shell::auth::{signed_in, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct NewVolumeQuery {
    pub project: String,
    pub service: String,
    pub error: Option<String>,
}

#[injectable]
pub struct ServiceVolumeUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[ui_controller("/", app)]
impl ServiceVolumeUiController {
    #[view("/projects/:project/services/:service/volumes/new")]
    #[middleware(SessionMiddleware)]
    async fn new_volume(&self, query: NewVolumeQuery) -> UiResult<ViewOutcome> {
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
        if !allowed.may_deploy() || !Tab::of(&service).contains(&Tab::Storage) {
            return Ok(Redirect::found(here).into());
        }

        layout::head("Add volume");
        let back = Tab::Storage.path(&project.slug, &service.slug);
        let action = format!("{here}/volumes");
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("{here}/volumes/new"),
        )
        .await;
        let page = NewVolumePage {
            action: &action,
            back: &back,
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            new_service_volume_page::render(&page).render().into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }
}
