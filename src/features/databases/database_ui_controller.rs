//! A managed database's own pages.

use std::sync::Arc;

use hypertext::prelude::*;
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::domain::entities::database::Engine;
use crate::features::databases::new_database_user_page::{self, NewDatabaseUserPage};
use crate::features::databases::restore_database_page::{self, RestoreDatabasePage};
use crate::infra::repositories::{access, services};
use crate::shell::auth::{said_at, signed_in, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct DatabaseForm {
    pub project: String,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
pub struct RestoreForm {
    pub project: String,
    pub service: String,
    pub error: Option<String>,
}

#[injectable]
pub struct DatabaseUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[ui_controller("/", app)]
impl DatabaseUiController {
    #[view("/projects/:project/databases/new")]
    #[middleware(SessionMiddleware)]
    async fn new_database(&self, query: DatabaseForm) -> UiResult<ViewOutcome> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(Redirect::found("/sign-in").into());
        };
        let Some((project, allowed)) =
            access::find_project(&self.state.database, &account, &query.project).await?
        else {
            return Ok(Redirect::found("/projects?error=no+such+project").into());
        };
        if !allowed.may_deploy() {
            return Ok(Redirect::found(format!("/projects/{}", project.slug)).into());
        }

        let action = format!("/projects/{}/databases", project.slug);
        let back = format!("/projects/{}", project.slug);
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("/projects/{}/databases/new", project.slug),
        )
        .await;

        layout::head("Create database");
        let (here, elsewhere): (Vec<_>, Vec<_>) = crate::infra::network::candidates_for(
            &self.state.database,
            crate::domain::values::capability::Capability::Store,
        )
        .await?
        .into_iter()
        .partition(|node| node.is_self);
        let here = match here.into_iter().next() {
            Some(node) => Some(node.name),
            None => crate::infra::network::me(&self.state.database)
                .await?
                .map(|node| node.name),
        };
        let page = crate::features::databases::new_database_page::NewDatabase {
            action: &action,
            back: &back,
            query_error: query.error.as_deref(),
            here: here.as_deref(),
            elsewhere: &elsewhere,
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            crate::features::databases::new_database_page::render(&page)
                .render()
                .into_inner()
        });

        Ok(frame.render(body).into_view().into())
    }

    #[view("/projects/:project/services/:service/users/new")]
    #[middleware(SessionMiddleware)]
    async fn new_user(&self, query: RestoreForm) -> UiResult<ViewOutcome> {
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
        let back = format!("/projects/{}/services/{}", project.slug, service.slug);
        if service.kind.engine() != Some(Engine::Postgres)
            || !service.is_ours()
            || !allowed.may_deploy()
        {
            return Ok(Redirect::found(back).into());
        }
        let here = format!("{back}/users/new");
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            here.clone(),
        )
        .await;
        layout::head("Create user");
        let action = format!("{back}/users");
        let page = NewDatabaseUserPage {
            action: &action,
            back: &back,
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            new_database_user_page::render(&page).render().into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }

    #[view("/projects/:project/services/:service/restore")]
    #[middleware(SessionMiddleware)]
    async fn restore(&self, query: RestoreForm) -> UiResult<ViewOutcome> {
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
        let back = format!("/projects/{}/services/{}", project.slug, service.slug);
        let Some(engine) = service.kind.engine().filter(|_| allowed.may_deploy()) else {
            return Ok(Redirect::found(back).into());
        };

        let data_dir = &self.state.config.node.data_dir;
        let elsewhere = crate::infra::backup::plan::elsewhere(&self.state.database, data_dir).await;
        let container = format!("{}.{}", project.slug, service.slug);
        let held_elsewhere = crate::infra::repositories::databases::primary_elsewhere(
            &self.state.database,
            &service.id,
        )
        .await?
        .is_some();
        if held_elsewhere
            || elsewhere.is_none()
                && !crate::infra::backup::kept_here(data_dir, &container, &engine.backup_files())
        {
            return Ok(Redirect::found(said_at(back, query.error.as_deref())).into());
        }
        let window = crate::infra::backup::window_of(
            data_dir,
            &container,
            &service.id,
            engine == Engine::Postgres
                && crate::infra::node::settings::archiving(&self.state.database).await,
        );
        let here = format!("{back}/restore");
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            here.clone(),
        )
        .await;
        layout::head("Restore into a copy");
        let page = RestoreDatabasePage {
            action: &here,
            back: &back,
            engine,
            window: &window,
            default_name: &format!("{}-restored", service.slug),
            elsewhere: elsewhere.as_deref(),
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            restore_database_page::render(&page).render().into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }
}
