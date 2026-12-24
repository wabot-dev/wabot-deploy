//! The page that makes a store.

use std::sync::Arc;

use hypertext::prelude::*;
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::domain::values::roles::Access;
use crate::features::buckets::restore_store_page::{self, RestoreStorePage};
use crate::infra::repositories::{access, services};
use crate::shell::auth::{said_at, signed_in, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct NewStoreForm {
    pub project: String,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
pub struct RestoreStoreForm {
    pub project: String,
    pub store: String,
    pub error: Option<String>,
}

#[injectable]
pub struct StoreUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[ui_controller("/", app)]
impl StoreUiController {
    #[view("/projects/:project/stores/new")]
    #[middleware(SessionMiddleware)]
    async fn new_store(&self, query: NewStoreForm) -> UiResult<ViewOutcome> {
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

        let derived = derived_address(&self.state, &project).await;
        let enabled = crate::infra::node::settings::buckets_enabled(&self.state.database).await;
        let (here, elsewhere): (Vec<_>, Vec<_>) = crate::infra::network::candidates_for(
            &self.state.database,
            crate::domain::values::capability::Capability::Store,
        )
        .await?
        .into_iter()
        .filter(|node| {
            node.is_self || crate::infra::network::errand::holds_stores(node.version.as_deref())
        })
        .partition(|node| node.is_self);
        let here = match here.into_iter().next() {
            Some(node) => Some(node.name),
            None => crate::infra::network::me(&self.state.database)
                .await?
                .map(|node| node.name),
        };

        let action = format!("/projects/{}/stores", project.slug);
        let back = format!("/projects/{}", project.slug);
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("/projects/{}/stores/new", project.slug),
        )
        .await;
        layout::head("Create store");
        let page = crate::features::buckets::new_store_page::NewStore {
            action: &action,
            back: &back,
            query_error: query.error.as_deref(),
            derived: derived.as_deref(),
            enabled,
            here: here.as_deref(),
            elsewhere: &elsewhere,
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            crate::features::buckets::new_store_page::render(&page)
                .render()
                .into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }

    #[view("/projects/:project/stores/:store/restore")]
    #[middleware(SessionMiddleware)]
    async fn restore(&self, query: RestoreStoreForm) -> UiResult<ViewOutcome> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(Redirect::found("/sign-in").into());
        };
        let Some((project, allowed)) =
            access::find_project(&self.state.database, &account, &query.project).await?
        else {
            return Ok(Redirect::found("/projects?error=no+such+project").into());
        };
        let Some(service) =
            services::in_project(&self.state.database, &project.id, &query.store).await?
        else {
            return Ok(Redirect::found(format!("/projects/{}", project.slug)).into());
        };
        let of_service = format!("/projects/{}/services/{}", project.slug, service.slug);
        if !restorable(&self.state, &project, &service, allowed).await {
            return Ok(Redirect::found(said_at(
                format!("{of_service}/buckets"),
                query.error.as_deref(),
            ))
            .into());
        }

        let derived = derived_address(&self.state, &project).await;
        let elsewhere = crate::infra::backup::plan::elsewhere(
            &self.state.database,
            &self.state.config.node.data_dir,
        )
        .await;
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("{of_service}/restore"),
        )
        .await;
        layout::head("Restore into a copy");
        let page = RestoreStorePage {
            action: &format!("/projects/{}/stores/{}/restore", project.slug, service.slug),
            back: &format!("{of_service}/buckets"),
            default_name: &format!("{}-restored", service.slug),
            derived: derived.as_deref(),
            elsewhere: elsewhere.as_deref(),
            error: query.error.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            restore_store_page::render(&page).render().into_inner()
        });
        Ok(frame.render(body).into_view().into())
    }
}

/// The address a new store gets under this node's domain, with `<name>`
/// for its own.
async fn derived_address(state: &ConsoleState, project: &Project) -> Option<String> {
    let domain = crate::infra::node::settings::domain(&state.database).await;
    let suffix = crate::infra::repositories::project_domain::public_domain_for(
        &state.database,
        project,
        domain.as_deref(),
    )
    .await?;
    Some(crate::infra::deploy::dns::suggested_hostname(
        "<name>",
        &project.slug,
        &suffix,
    ))
}

/// Whether a restore of this store could do anything but refuse: somebody
/// who may press it, a store kept here, and a backup to look in.
pub async fn restorable(
    state: &ConsoleState,
    project: &Project,
    service: &Service,
    allowed: Access,
) -> bool {
    let data_dir = &state.config.node.data_dir;
    allowed.may_deploy()
        && service.kind.is_store()
        && service.is_ours()
        && crate::infra::deploy::stores::held_elsewhere(&state.database, &service.id)
            .await
            .is_none()
        && (crate::infra::backup::plan::elsewhere(&state.database, data_dir)
            .await
            .is_some()
            || crate::infra::backup::kept_here(
                data_dir,
                &format!("{}.{}", project.slug, service.slug),
                &[crate::domain::policies::garage::DATA_VOLUME],
            ))
}
