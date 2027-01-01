//! A service's pages: what it is doing, what it says, and how it is set
//! up.

use std::sync::Arc;

use hypertext::prelude::*;

use crate::features::services::service_settings_page::{Panel, Tab};
use serde::Deserialize;
use wabot::prelude::*;
use wabot::ui::hypertext::IntoView;

use crate::features::services::texts::t;
use crate::infra::repositories::access;
use crate::infra::repositories::config_history;
use crate::infra::repositories::ports;
use crate::infra::repositories::releases;
use crate::infra::repositories::services;

use crate::shell::auth::{signed_in, SessionMiddleware};
use crate::shell::layouts::layout;
use crate::shell::layouts::shell::{Frame, Section};
use crate::shell::state::ConsoleState;

#[derive(Debug, Deserialize, Validate)]
pub struct ServiceForm {
    pub project: String,
    pub error: Option<String>,
}

#[derive(Debug, Deserialize, Validate)]
pub struct ServicePage {
    pub project: String,
    pub service: String,
    pub error: Option<String>,
}

/// The log of one copy of a service.
#[derive(Debug, Deserialize, Validate)]
pub struct ServiceLogs {
    pub project: String,
    pub service: String,
    /// Which copy. Absent means the lowest one running here, which is
    /// the primary of a database and the only copy of most services.
    ///
    /// A **string**, parsed below. A query parameter is text, and the
    /// framework hands the field exactly what was in the URL — so a
    /// `u32` here answered `?slot=2` with `invalid type: string "2",
    /// expected u32` and a page of JSON where the log should have been.
    /// This is the console's only numeric query parameter, which is why
    /// nothing had found it.
    pub slot: Option<String>,

    /// What to look for in everything kept. Absent is no search.
    pub q: Option<String>,
    /// Which page of the matches, 1-based. A string for the reason `slot`
    /// is one.
    pub page: Option<String>,
    /// A line number to open the history around, from a match.
    pub at: Option<String>,

    /// Show everything kept rather than the end of the live file.
    ///
    /// The default is the last window of what is being written now,
    /// which is what somebody watching a deployment wants. This is for
    /// the other question — *what has this been doing* — whose answer is
    /// on the far side of one or more restarts.
    ///
    /// A string for the same reason `slot` is: a query parameter is text.
    pub all: Option<String>,
}

/// The same service, from the page that changes it.
///
/// Its own struct rather than a shared one: `checked` is produced by
/// the port form and belongs where that form is, and a page that
/// accepts a parameter nothing sends it invites somebody to send it.
#[derive(Debug, Deserialize, Validate)]
pub struct ServiceSettings {
    pub project: String,
    pub service: String,
    /// Which tab, from the path. Absent on the bare `/settings`, which
    /// redirects to the first one a service has.
    pub tab: Option<String>,
    pub error: Option<String>,
    /// What a DNS check just said, carried back from the POST that ran
    /// it. Not stored: it describes the world a second ago, and the
    /// next attempt asks again.
    pub checked: Option<String>,
}

#[injectable]
pub struct ServiceUiController {
    state: Arc<ConsoleState>,
    auth: Arc<Auth>,
}

#[ui_controller("/", app)]
impl ServiceUiController {
    #[view("/projects/:project/services/new")]
    #[middleware(SessionMiddleware)]
    async fn new_service(&self, query: ServiceForm) -> UiResult<ViewOutcome> {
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

        let action = format!("/projects/{}/services", project.slug);
        let back = format!("/projects/{}", project.slug);
        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("/projects/{}/services/new", project.slug),
        )
        .await;

        layout::head("Create service");
        // The account's language, around the render and no wider:
        // the strings are read here, and nothing awaits inside.
        let (here, elsewhere): (Vec<_>, Vec<_>) = crate::infra::network::candidates_for(
            &self.state.database,
            crate::domain::values::capability::Capability::Host,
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
        let left = self.state.deployer.memory_left_here().await;
        let page = crate::features::services::new_service_page::NewService {
            action: &action,
            back: &back,
            query_error: query.error.as_deref(),
            here: here.as_deref(),
            elsewhere: &elsewhere,
            left,
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            crate::features::services::new_service_page::render(&page)
                .render()
                .into_inner()
        });

        Ok(frame.render(body).into_view().into())
    }

    /// What this service is doing, and where to reach it.
    ///
    /// Reading, and the one action that belongs with it — deploying a
    /// release. Everything that *configures* the service lives on
    /// [`Self::settings`]: the two answer different questions, and a
    /// page somebody keeps open while a deployment lands should not be
    /// a page covered in forms they are not filling in.
    #[view("/projects/:project/services/:service")]
    #[middleware(SessionMiddleware)]
    async fn service(&self, query: ServicePage) -> UiResult<ViewOutcome> {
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

        let ports = ports::of_service(&self.state.database, &service.id).await?;
        let versions = crate::domain::entities::release::Release::versions(
            &releases::of_service(&self.state.database, &service.id).await?,
        );

        // Whether each HTTPS name has a certificate yet. Asked here
        // rather than assumed: the certificate arrives seconds after
        // the route does, and a page that showed the name as ready
        // would be wrong for exactly the window somebody is looking at
        // it.
        let mut secured = std::collections::BTreeSet::new();
        for port in &ports {
            if let Some(hostname) = &port.hostname {
                if crate::infra::edge::certs::settled(&self.state.database, hostname).await {
                    secured.insert(hostname.clone());
                }
            }
        }
        let observed = self
            .state
            .deployer
            .observe_service(&project, &service)
            .await;
        // The address and the reason live on the copy that runs here —
        // a service is *n* of them now, and this page still shows one.
        let here =
            crate::infra::repositories::replicas::here_for(&self.state.database, &service.id)
                .await?;
        // Where every copy of it runs, and the nodes it could run on.
        // Both only matter when this node is the one that decides — a
        // service that arrived from elsewhere is placed from there.
        let placements = self
            .state
            .deployer
            .as_observed(
                &project,
                &service,
                crate::infra::repositories::replicas::of_service(&self.state.database, &service.id)
                    .await?,
            )
            .await;
        let nodes = crate::infra::network::all(&self.state.database).await?;
        // Who could answer for a name, and who was asked to. Only a
        // node with an address the world can dial: sending a hostname
        // to one without would publish a name that resolves to nothing.
        //
        // This node among them, like any other. It used to be left out
        // on the grounds that it always serves its own names — which
        // read the model backwards. The only thing separating a private
        // node from a public one is whether it exposes its own address,
        // so a node can own a service and have it served from somewhere
        // else entirely, and whether it answers for its own names is a
        // decision like every other one on this page.
        //
        // The engine's own row, when this service is one. The card it
        // fills in stands in for the image field and the environment
        // editor, neither of which a managed database has.
        let engine = match service.kind.is_database() {
            true => {
                crate::infra::repositories::databases::of_service(&self.state.database, &service.id)
                    .await?
            }
            false => None,
        };
        // The address a connection string names. Reserved rather than
        // observed, so the page shows the same one whether or not the
        // container happens to be up — which is the whole point of
        // reserving it.
        let reserved_address = match (&engine, here.as_ref().and_then(|r| r.reserved_host)) {
            (Some(_), Some(host)) => {
                let index = crate::infra::repositories::projects::ensure_network_index(
                    &self.state.database,
                    &project.id,
                )
                .await?;
                crate::infra::runtime::network::ProjectNetwork::new(index)
                    .and_then(|net| net.reserved_address(host))
                    .ok()
                    .map(|address| address.to_string())
            }
            // A primary on another node has no address in this node's
            // bridge, and what the card waits on is whether it has run —
            // which the address that node reported says.
            (Some(row), None) => placements
                .iter()
                .find(|replica| replica.slot == row.primary_slot && !replica.is_here())
                .and_then(|replica| replica.address.clone()),
            _ => None,
        };

        // Which nodes still have an instruction about this service waiting
        // to be collected. A copy elsewhere with no address is stopped, or
        // not yet told, or told and not yet reporting — and the page had
        // one word for all three.
        let queued: Vec<String> = crate::infra::network::errand::all(&self.state.database)
            .await?
            .into_iter()
            .filter(|record| record.done_at.is_none())
            .filter(|record| {
                record.payload.get("service").and_then(|name| name.as_str())
                    == Some(service.name.as_str())
            })
            .map(|record| record.node_id)
            .collect();

        // Every name a managed database answers to, from the one function
        // that decides them — the same list the certificate is built from,
        // so the page cannot name something the certificate does not cover.
        let names = match service.kind.is_database() {
            true => {
                crate::infra::deploy::certificate_names(&self.state.database, &project, &service)
                    .await
            }
            false => Vec::new(),
        };

        // Whether this node signs the certificate, which is the one thing
        // the connection string needs from that decision: with a public
        // authority it carries no `sslrootcert`, because the client's own
        // trust store is what checks it. The rest of the certificate — its
        // state, and where it comes from — is a decision, so it lives in
        // settings with the name and the port.
        let signs_here = match names.first() {
            Some(name) => matches!(
                crate::infra::edge::policy::for_name(&self.state.database, name)
                    .await
                    .renew_with,
                crate::infra::edge::policy::RenewWith::SelfSigned
            ),
            None => false,
        };

        // What each copy on this machine is using. One read of the
        // cgroups, for the table below — a copy elsewhere is measured by
        // the node running it, and this map simply has no entry for it.
        let used = self.state.deployer.memory().await.containers;
        let busy = self.state.busy().await;
        // Which copies the edge stopped sending to. One read of the
        // health map, for the whole table below.
        let silent = self.state.deployer.not_answering(&service).await;
        // What a restore of this database could reach. Read here rather
        // than in the card so the card stays a function of its argument.
        let window = match service.kind == crate::domain::entities::service::Kind::Postgres {
            true => crate::infra::backup::window_of(
                &self.state.config.node.data_dir,
                &format!("{}.{}", project.slug, service.slug),
                &service.id,
                crate::infra::node::settings::archiving(&self.state.database).await,
            ),
            false => crate::infra::backup::Window::NotKeeping,
        };
        let stuck = engine
            .as_ref()
            .filter(|_| service.kind == crate::domain::entities::service::Kind::Postgres)
            .map(|row| {
                crate::infra::deploy::database::waiting_to_archive(
                    &self.state.config.node.data_dir,
                    &crate::domain::entities::replica::container_id_for(
                        &project.slug,
                        &service.slug,
                        row.primary_slot,
                    ),
                )
            })
            .filter(|waiting| {
                crate::domain::policies::wal::stuck(waiting.since, crate::infra::clock::now_ms())
            });
        // Whether any backup here holds a copy of *this* database, which
        // is what decides if there is anything to restore. The window
        // above measures the archived log, and a log with no base backup
        // to replay onto reaches nothing — that is `NoAnchor`, and it is
        // exactly the state where a restore form would only ever refuse.
        //
        // **Or the backups are somewhere else.** With a remote
        // destination there is nothing here to find — the staging copy is
        // removed when the transfer succeeds — and asking the bucket
        // "have you got one" on every page render would make an unrelated
        // page depend on somebody's network. So the card is offered, and
        // the search happens when the form is submitted: `restore_one`
        // looks in both places and takes the newer.
        let elsewhere = match service.kind.is_database() {
            true => {
                crate::infra::backup::plan::elsewhere(
                    &self.state.database,
                    &self.state.config.node.data_dir,
                )
                .await
            }
            false => None,
        };
        let held_on = crate::infra::repositories::databases::primary_elsewhere(
            &self.state.database,
            &service.id,
        )
        .await?
        .map(|node| node.name);
        let restorable = held_on.is_none()
            && service.kind.engine().is_some_and(|engine| {
                elsewhere.is_some()
                    || crate::infra::backup::kept_here(
                        &self.state.config.node.data_dir,
                        &format!("{}.{}", project.slug, service.slug),
                        &engine.backup_files(),
                    )
            });
        // What this service keeps, which is a row per volume and a
        // directory per copy of it.
        let volumes =
            crate::infra::repositories::volumes::of_service(&self.state.database, &service.id)
                .await
                .unwrap_or_default();
        // And what each copy here holds.
        let disk: std::collections::BTreeMap<String, Option<u64>> = placements
            .iter()
            .filter(|replica| replica.is_here() && !replica.evicted())
            .map(|replica| {
                let data_dir = &self.state.config.node.data_dir;
                let container = replica.container_id(&project.slug, &service.slug);
                let held = self
                    .state
                    .volumes
                    .or_walk(std::path::Path::new(&container), || {
                        crate::infra::repositories::volumes::used_by(data_dir, &container)
                    });
                (replica.id.clone(), held)
            })
            .collect();

        let deploying = crate::infra::deploy::jobs::deploying(&self.state.container)
            .await
            .contains(&service.id);
        // Built once and shared by the badge and the control, so the
        // page cannot show "running" beside a play button.
        let cell = crate::features::services::service_state_component::state_cell(
            &observed,
            deploying,
            crate::features::services::service_state_component::where_it_runs(&placements),
            crate::features::services::service_state_component::elsewhere_of(
                service.desired_state,
                &placements,
            ),
        );
        // The tab, because every use of this link is about the image or
        // the tag: a bare `/settings` is a redirect now, and sending
        // somebody through one to reach a named section is a hop that
        // exists only because the caller did not say what it wanted.
        let settings = Tab::Image.path(&project.slug, &service.slug);
        let domain = crate::infra::node::settings::domain(&self.state.database).await;
        let exposure = crate::features::services::service_ports_component::exposure(
            &service,
            &project.slug,
            &ports,
            domain.as_deref(),
        );
        let registry = crate::infra::registry::name_of(&self.state.database, &project).await;
        let push = crate::features::services::service_push_component::push(
            &service,
            &project.slug,
            registry.as_deref(),
        );

        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("/projects/{}/services/{}", project.slug, service.slug),
        )
        .await;

        let mut users = Vec::new();
        if let Some(row) = engine.as_ref().filter(|_| allowed.may_deploy()) {
            let held = crate::infra::repositories::connections::to_target(
                &self.state.database,
                &service.id,
            )
            .await?;
            for user in crate::infra::repositories::database_users::of_database(
                &self.state.database,
                &service.id,
            )
            .await?
            {
                let used_by = match held
                    .iter()
                    .find(|connection| connection.database_user_id.as_deref() == Some(&*user.id))
                {
                    Some(connection) => {
                        services::find(&self.state.database, &connection.service_id)
                            .await?
                            .map(|service| service.slug)
                    }
                    None => None,
                };
                users.push(
                    crate::features::databases::database_cards_component::UserShown {
                        url: crate::infra::deploy::connections::of_a_database(
                            row,
                            &names,
                            signs_here,
                            &user.name,
                            &user.password,
                            crate::domain::entities::connection::Field::Url,
                        ),
                        id: user.id,
                        name: user.name,
                        access: user.access,
                        used_by,
                    },
                );
            }
        }

        layout::head(&service.name);
        layout::live();
        let running = crate::features::services::service_running_component::Running {
            project_slug: &project.slug,
            service_slug: &service.slug,
            used: &used,
            busy: busy.as_ref(),
            disk: &disk,
            silent: &silent,
        };
        let page = crate::features::services::service_page::ServiceDetail {
            project: &project,
            service: &service,
            allowed,
            error: query.error.as_deref(),
            settings_path: &settings,
            cell: &cell,
            here: here.as_ref(),
            exposure: &exposure,
            placements: &placements,
            nodes: &nodes,
            queued: &queued,
            running,
            volumes: &volumes,
            engine: engine
                .as_ref()
                .map(|row| crate::features::services::service_page::Engine {
                    row,
                    address: reserved_address.clone(),
                    names: &names,
                    signs_here,
                    host_port: ports.first().and_then(|port| port.host_port),
                    window: &window,
                    stuck,
                    elsewhere: elsewhere.as_deref(),
                    restorable,
                    held_on: held_on.as_deref(),
                    users: &users,
                }),
            versions: &versions,
            push: push.as_ref(),
        };
        // The account's language, around the render and no wider:
        // the strings are read here, and nothing awaits inside.
        let body = crate::shell::texts::language::scoped(account.language, || {
            crate::features::services::service_page::render(&page)
                .render()
                .into_inner()
        });

        Ok(frame.render(body).into_view().into())
    }

    /// What one copy of this service is saying, now.
    ///
    /// Its own page rather than a panel on the service page: a log is
    /// read for minutes at a time and wants the height, and the service
    /// page is the one somebody keeps open while a deployment lands.
    ///
    /// **Complete without JavaScript.** The window of the log renders
    /// into the page, so this works with scripting off — the stream only
    /// adds what arrives after. That is the console's rule, and a log
    /// viewer that needed a script would break in exactly the situation
    /// somebody opens one: a node that is not well.
    #[view("/projects/:project/services/:service/logs")]
    #[middleware(SessionMiddleware)]
    async fn logs(&self, query: ServiceLogs) -> UiResult<ViewOutcome> {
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

        // Every copy, read once — this used to ask twice for the same
        // rows to answer two questions about them.
        let copies: Vec<crate::domain::entities::replica::Replica> =
            crate::infra::repositories::replicas::of_service(&self.state.database, &service.id)
                .await?
                .into_iter()
                .filter(|replica| !replica.evicted())
                .collect();
        // The copies that run **here**, whose log is a file on this disk.
        let mut mine: Vec<u32> = copies
            .iter()
            .filter(|replica| replica.is_here())
            .map(|replica| replica.slot)
            .collect();
        mine.sort_unstable();
        // And the ones elsewhere, which this node now asks for rather
        // than telling somebody to go and look. The page said "open the
        // console of the node holding it" because there was no way to
        // ask; phase 9 built the road and this is what it was for.
        let mut away: Vec<(u32, String)> = copies
            .iter()
            .filter(|replica| !replica.is_here())
            .filter_map(|replica| {
                replica
                    .node_id
                    .clone()
                    .map(|node_id| (replica.slot, node_id))
            })
            .collect();
        away.sort_unstable_by_key(|(slot, _)| *slot);
        let mut readable: Vec<u32> = mine
            .iter()
            .copied()
            .chain(away.iter().map(|(s, _)| *s))
            .collect();
        readable.sort_unstable();

        // Anything that is not a copy of this service falls back to the
        // first one rather than erroring: a stale link or a hand-typed
        // number should show a log, not a refusal.
        let slot = query
            .slot
            .as_deref()
            .and_then(|slot| slot.parse::<u32>().ok())
            .filter(|slot| readable.contains(slot))
            .or(readable.first().copied());
        let everything = query.all.is_some();
        // Which machine the chosen copy is on. `None` is here, and the
        // readings below branch on it: a log fetched over the network has
        // nothing to search locally and no generations this node can
        // count.
        let holder = slot.and_then(|slot| {
            away.iter()
                .find(|(one, _)| *one == slot)
                .map(|(_, node)| node.clone())
        });
        let container = slot.filter(|_| holder.is_none()).map(|slot| {
            crate::domain::entities::replica::container_id_for(&project.slug, &service.slug, slot)
        });
        // Asked for now, and the refusal is the page's to print: a node
        // with no overlay session, a copy that has written nothing, a
        // grant withdrawn since. Every one of those is a sentence
        // somebody can act on.
        let (remote_text, remote_error) = match (&holder, slot) {
            (Some(node), Some(slot)) => match crate::infra::network::replica_log(
                &self.state.database,
                node,
                &project.name,
                &service.name,
                slot,
                everything,
            )
            .await
            {
                Ok(read) => (Some(read), None),
                Err(reason) => (None, Some(reason)),
            },
            _ => (None, None),
        };
        // Two readings of one file, and the difference is which question
        // is being asked. The live tail is for watching; the whole kept
        // history — every rotated generation and the live file as one —
        // is for finding out what happened before the restart.
        let opened = match (&container, everything) {
            (Some(container), false) => crate::infra::deploy::logs::read_from(
                &self.state.config.node.data_dir,
                container,
                0,
            ),
            (Some(container), true) => {
                crate::infra::deploy::logs::kept(
                    &self.state.config.node.data_dir,
                    container,
                    crate::infra::network::api::MAX_LOG,
                )
                // A container with no file at all reads as absent
                // here too, which is the distinction the page makes
                // below.
                .or_else(|| {
                    crate::infra::deploy::logs::read_from(
                        &self.state.config.node.data_dir,
                        container,
                        0,
                    )
                })
            }
            (None, _) => None,
        };
        // Searching, and reading a match in context. Both over the whole
        // kept history — the line somebody wants is usually before the
        // restart that made them look, which is the reason this exists at
        // all.
        use crate::features::services::service_logs_page::PER_PAGE;
        const RADIUS: usize = 12;
        let needle = query
            .q
            .as_deref()
            .map(str::trim)
            .filter(|needle| !needle.is_empty())
            .map(str::to_string);
        let page = query
            .page
            .as_deref()
            .and_then(|page| page.parse::<usize>().ok())
            .filter(|page| *page >= 1)
            .unwrap_or(1);
        let found = match (&container, &needle) {
            (Some(container), Some(needle)) => Some(crate::infra::deploy::logs::search(
                &self.state.config.node.data_dir,
                container,
                needle,
                (page - 1) * PER_PAGE,
                PER_PAGE,
            )),
            _ => None,
        };
        let at = query.at.as_deref().and_then(|at| at.parse::<usize>().ok());
        let window = match (&container, at) {
            (Some(container), Some(at)) => crate::infra::deploy::logs::around(
                &self.state.config.node.data_dir,
                container,
                at,
                RADIUS,
            ),
            _ => Vec::new(),
        };

        // Whether there is older history to offer, so the link is absent
        // when it would lead to the same bytes.
        let has_history = container
            .as_ref()
            .map(|container| {
                crate::infra::deploy::logs::kept_generations(
                    &self.state.config.node.data_dir,
                    container,
                ) > 0
            })
            .unwrap_or(false);
        // Whether there is a file at all, kept apart from whether it
        // has anything in it — see the page.
        let kept = opened.is_some() || remote_text.is_some();
        // A copy elsewhere's offset is a place in that node's file, which
        // is where its stream is asked to go on from.
        let (text, from) = match (&opened, &remote_text) {
            (Some(chunk), _) => (chunk.text.clone(), chunk.next),
            (None, Some(read)) => (read.text.clone(), read.next),
            (None, None) => (String::new(), 0),
        };
        let elsewhere = !away.is_empty();
        // Even when the reading failed: the stream asks again, and fills
        // the panel once that node answers.
        let follows = match &holder {
            None => true,
            Some(node) => crate::infra::network::follows_logs(&self.state.database, node).await,
        };

        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            format!("/projects/{}/services/{}/logs", project.slug, service.slug),
        )
        .await;

        layout::head(&format!("{} logs", service.name));
        let (project_slug, service_slug) = (project.slug.clone(), service.slug.clone());
        let (for_island, service_for_island) = (project_slug.clone(), service_slug.clone());
        let logs = crate::features::services::service_logs_page::Logs {
            project_slug: &project_slug,
            service: &service,
            may_deploy: allowed.may_deploy(),
            readable: &readable,
            slot,
            holder: holder.as_deref(),
            follows,
            elsewhere,
            everything,
            has_history,
            kept,
            text: &text,
            from,
            remote_error: remote_error.as_deref(),
            needle: needle.as_deref().unwrap_or_default(),
            page,
            found: found.as_ref(),
            at,
            window: &window,
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            crate::features::services::service_logs_page::render(&logs)
                .render()
                .into_inner()
        });

        // One stream, for the copy being read. The island needs to know
        // which — a page that opened the wrong slot's stream would show
        // a log that did not match the one it rendered.
        //
        // No stream for a copy on a node too old to follow it: the island
        // still opens the log at its end and offers it the whole window.
        let said = |words: &'static str| {
            crate::shell::texts::language::scoped(account.language, || t(words).to_string())
        };
        let mut props = serde_json::json!({
            "boundary": crate::infra::deploy::logs::BOUNDARY,
            "stamp": crate::infra::deploy::logs::STAMP_PATTERN,
            "full": said("Fill the window"),
            "leave": said("Back to the page"),
        });
        if let Some(slot) = slot.filter(|_| follows) {
            props["project"] = for_island.into();
            props["service"] = service_for_island.into();
            props["slot"] = slot.into();
            props["from"] = from.into();
            props["following"] = said("Following").into();
            props["reconnecting"] = said("Reconnecting…").into();
        }
        let body = wabot::ui::hypertext::island(
            "logs-live",
            &props,
            hypertext::Raw::dangerously_create(&body),
        )
        .render()
        .into_inner();

        Ok(frame.render(body).into_view().into())
    }

    /// How this service is configured, and everything that changes it.
    ///
    /// Split from [`Self::service`] because the two are read at
    /// different moments: the service page is open while a deployment
    /// lands, this one is opened to change something and left again.
    /// Every form that used to crowd that page is here, and every POST
    /// behind them comes back here rather than to the page it left.
    /// The bare path is not a page: it sends you to the first tab this
    /// service has, so there is one place each section lives and one URL
    /// that names it.
    #[view("/projects/:project/services/:service/settings")]
    #[middleware(SessionMiddleware)]
    async fn settings_root(&self, query: ServiceSettings) -> UiResult<ViewOutcome> {
        let Some(account) = signed_in(&self.auth) else {
            return Ok(Redirect::found("/sign-in").into());
        };
        let Some((project, _)) =
            access::find_project(&self.state.database, &account, &query.project).await?
        else {
            return Ok(Redirect::found("/projects?error=no+such+project").into());
        };
        let Some(service) =
            services::in_project(&self.state.database, &project.id, &query.service).await?
        else {
            return Ok(Redirect::found(format!("/projects/{}", project.slug)).into());
        };
        let first = Tab::of(&service)[0];
        Ok(Redirect::found(first.path(&project.slug, &service.slug)).into())
    }

    #[view("/projects/:project/services/:service/settings/:tab")]
    #[middleware(SessionMiddleware)]
    async fn settings(&self, query: ServiceSettings) -> UiResult<ViewOutcome> {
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
        // Every control on this page is one a viewer would be refused,
        // so they get the page they may read instead of a form that
        // lies to them. The check that matters is still on each POST.
        if !allowed.may_deploy() {
            return Ok(Redirect::found(here).into());
        }

        // A tab this kind of service does not have goes to the first one
        // it does, rather than rendering a page with nothing on it. That
        // covers a hand-typed URL and, more usefully, a link kept from
        // before a service became something else.
        let tabs = Tab::of(&service);
        let Some(tab) = query
            .tab
            .as_deref()
            .and_then(Tab::parse)
            .filter(|tab| tabs.contains(tab))
        else {
            return Ok(Redirect::found(tabs[0].path(&project.slug, &service.slug)).into());
        };

        let ports = ports::of_service(&self.state.database, &service.id).await?;

        // **Only what this tab draws.** Eight tabs used to read every
        // one's data on every render — the certificate of every port, the
        // whole environment history, the placement candidates and two
        // sweeps of the errand table — for a page that shows one of them.
        let panel = match tab {
            Tab::Database => {
                let names = crate::infra::deploy::certificate_names(
                    &self.state.database,
                    &project,
                    &service,
                )
                .await;
                let certificate = match names.first() {
                    Some(name) => {
                        let facts =
                            crate::shell::state::certificate_facts_for(&self.state, name).await;
                        let policy =
                            crate::infra::edge::policy::for_name(&self.state.database, name).await;
                        let state =
                            crate::shell::components::node_certificate::CertificateState::read(
                                &facts,
                                Some(name),
                                policy.last_error.clone(),
                                self.state.certificates.phase(),
                                !crate::infra::node::settings::acme_enabled(&self.state.database)
                                    .await,
                            );
                        let cells = crate::shell::components::node_certificate::certificate_cells(
                            &state,
                            &facts,
                            Some(name),
                        );
                        Some((policy, cells))
                    }
                    None => None,
                };
                Panel::Database {
                    name: names.first().cloned(),
                    actions: (
                        format!("{here}/database/name"),
                        format!("{here}/database/certificate"),
                        format!("{here}/database/publish"),
                    ),
                    certificate,
                    host_port: ports.first().and_then(|port| port.host_port),
                    acme: crate::infra::node::settings::acme_enabled(&self.state.database).await,
                }
            }
            Tab::Image => {
                let registry =
                    crate::infra::registry::name_of(&self.state.database, &project).await;
                let ignored_by = self
                    .holders_older_than(
                        &service,
                        crate::infra::network::errand::runs_chosen_commands,
                    )
                    .await?;
                Panel::Image {
                    push: crate::features::services::service_push_component::push(
                        &service,
                        &project.slug,
                        registry.as_deref(),
                    ),
                    project_settings: format!("/projects/{}/settings", project.slug),
                    ignored_by,
                }
            }
            Tab::Logs => Panel::Logs {
                ignored_by: self
                    .holders_older_than(&service, crate::infra::network::errand::keeps_log_settings)
                    .await?,
            },
            Tab::Access => {
                let door = crate::domain::values::allowlist::Door::Service(service.id.clone());
                let allowlist =
                    crate::infra::repositories::allowlists::of(&self.state.database, &door).await?;
                let admitted =
                    crate::infra::repositories::allowlists::admitted(&self.state.database, &door)
                        .await?;
                let used = crate::infra::repositories::allowlist_sets::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?;
                let sets = crate::infra::repositories::allowlist_sets::of_project(
                    &self.state.database,
                    &project.id,
                )
                .await?
                .into_iter()
                .map(|set| {
                    let chosen = used.iter().any(|held| held.id == set.id);
                    (set, chosen)
                })
                .collect();
                // The same rule `tell_edges` applies, read off the same
                // rows, so the page names exactly the nodes it skipped.
                let mut withheld: Vec<String> = Vec::new();
                if !admitted.is_everyone() {
                    let nodes = crate::infra::network::all(&self.state.database).await?;
                    for (_, node_id) in crate::infra::repositories::edges::of_service(
                        &self.state.database,
                        &service.id,
                    )
                    .await?
                    {
                        let Some(node) = nodes.iter().find(|node| node.id == node_id) else {
                            continue;
                        };
                        if !node.is_self
                            && !crate::infra::network::errand::reads_allowlists(
                                node.version.as_deref(),
                            )
                            && !withheld.contains(&node.name)
                        {
                            withheld.push(node.name.clone());
                        }
                    }
                }
                Panel::Access {
                    allowlist,
                    admitted,
                    sets,
                    shared_at: format!("/projects/{}/settings/allowlists", project.slug),
                    withheld,
                    refused: crate::infra::firewall::last_error(&self.state.database).await,
                }
            }
            Tab::Environment => {
                let joined = crate::infra::repositories::env_groups::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?;
                let groups = crate::infra::repositories::env_groups::of_project(
                    &self.state.database,
                    &project.id,
                )
                .await?
                .into_iter()
                .map(|group| {
                    let chosen = joined.iter().any(|held| held.id == group.id);
                    (group, chosen)
                })
                .collect();
                let mut connections = Vec::new();
                for held in crate::infra::repositories::connections::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?
                {
                    let Some(target) =
                        services::find(&self.state.database, &held.target_id).await?
                    else {
                        continue;
                    };
                    let bucket = match &held.bucket_id {
                        Some(id) => crate::infra::repositories::object_stores::buckets(
                            &self.state.database,
                            &target.id,
                        )
                        .await?
                        .into_iter()
                        .find(|bucket| &bucket.id == id)
                        .map(|bucket| bucket.name.to_string()),
                        None => None,
                    };
                    let user = match &held.database_user_id {
                        Some(id) => {
                            crate::infra::repositories::database_users::find(
                                &self.state.database,
                                id,
                            )
                            .await?
                        }
                        None => None,
                    };
                    let key = match &held.bucket_key_id {
                        Some(id) => crate::infra::repositories::object_stores::keys_of_store(
                            &self.state.database,
                            &target.id,
                        )
                        .await?
                        .into_iter()
                        .find(|key| &key.id == id),
                        None => None,
                    };
                    connections.push(
                        crate::features::services::service_settings_page::ConnectionShown {
                            id: held.id.clone(),
                            to: match bucket {
                                Some(bucket) => format!("{} / {bucket}", target.slug),
                                None => target.slug.clone(),
                            },
                            as_whom: match (user, key) {
                                (Some(user), _) => {
                                    format!("{} · {}", user.name, user.access.as_str())
                                }
                                (None, Some(key)) => format!(
                                    "{} · {}",
                                    key.name,
                                    match key.access.can_write() {
                                        true => "write",
                                        false => "read",
                                    }
                                ),
                                (None, None) => String::new(),
                            },
                            variables: held
                                .variables
                                .iter()
                                .map(|(name, field)| format!("{name} ← {}", field.as_str()))
                                .collect(),
                        },
                    );
                }
                Panel::Environment {
                    env_text: service
                        .env
                        .iter()
                        .map(|(key, value)| format!("{key}={value}\n"))
                        .collect(),
                    history: config_history::of_service(&self.state.database, &service.id).await?,
                    groups,
                    shared_at: format!("/projects/{}/settings/environment", project.slug),
                    connections,
                }
            }
            Tab::Resources => Panel::Resources,
            Tab::Storage => Panel::Storage {
                volumes: crate::infra::repositories::volumes::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?,
                add: format!("{here}/volumes"),
            },
            Tab::Network => {
                let domain = crate::infra::node::settings::domain(&self.state.database).await;
                // Whether each HTTPS name has a certificate yet. Asked
                // rather than assumed: the certificate arrives seconds
                // after the route does, and a page that showed the name as
                // ready would be wrong for exactly the window somebody is
                // looking at it.
                let mut secured = std::collections::BTreeSet::new();
                let mut certificates = Vec::new();
                for port in &ports {
                    let Some(hostname) = &port.hostname else {
                        continue;
                    };
                    if crate::infra::edge::certs::settled(&self.state.database, hostname).await {
                        secured.insert(hostname.clone());
                    }
                    let facts =
                        crate::shell::state::certificate_facts_for(&self.state, hostname).await;
                    let policy =
                        crate::infra::edge::policy::for_name(&self.state.database, hostname).await;
                    let state = crate::shell::components::node_certificate::CertificateState::read(
                        &facts,
                        Some(hostname),
                        // A name's own failure only. The node-wide reason
                        // belongs to the node's domain, and reading it here
                        // would blame this name for that one.
                        None,
                        self.state.certificates.phase(),
                        !crate::infra::node::settings::acme_enabled(&self.state.database).await,
                    );
                    let cells = crate::shell::components::node_certificate::certificate_cells(
                        &state,
                        &facts,
                        Some(hostname),
                    );
                    certificates.push((port.id.clone(), hostname.clone(), cells, policy));
                }
                let mut redirects = Vec::new();
                for redirect in crate::infra::repositories::redirects::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?
                {
                    let facts =
                        crate::shell::state::certificate_facts_for(&self.state, &redirect.hostname)
                            .await;
                    let state = crate::shell::components::node_certificate::CertificateState::read(
                        &facts,
                        Some(&redirect.hostname),
                        None,
                        self.state.certificates.phase(),
                        !crate::infra::node::settings::acme_enabled(&self.state.database).await,
                    );
                    let cells = crate::shell::components::node_certificate::certificate_cells(
                        &state,
                        &facts,
                        Some(&redirect.hostname),
                    );
                    redirects.push((redirect, cells));
                }
                let add_redirect = (service.is_ours()
                    && ports.iter().any(|port| port.hostname.is_some()))
                .then(|| format!("{here}/redirects/new"));
                Panel::Network {
                    redirects,
                    add_redirect,
                    remove_redirect: format!("{here}/redirects"),
                    certificates,
                    secured,
                    domain,
                    add: format!("{here}/ports"),
                    public_nodes: crate::infra::network::edge_candidates(&self.state.database)
                        .await?,
                    serving: crate::infra::repositories::edges::of_service(
                        &self.state.database,
                        &service.id,
                    )
                    .await?,
                    orders: crate::infra::network::errand::all(&self.state.database)
                        .await
                        .unwrap_or_default(),
                    ports: ports.clone(),
                }
            }
            Tab::Replicas => Panel::Replicas {
                primary: crate::infra::repositories::databases::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?
                .map(|row| row.primary_slot),
                placements: crate::infra::repositories::replicas::of_service(
                    &self.state.database,
                    &service.id,
                )
                .await?,
                nodes: crate::infra::network::candidates_for(
                    &self.state.database,
                    service.kind.placement_capability(),
                )
                .await?,
                silent: self.state.deployer.not_answering(&service).await,
                queued: crate::infra::network::errand::all(&self.state.database)
                    .await?
                    .into_iter()
                    .filter(|record| record.done_at.is_none())
                    .filter(|record| {
                        record.payload.get("service").and_then(|name| name.as_str())
                            == Some(service.name.as_str())
                    })
                    .map(|record| record.node_id)
                    .collect(),
            },
            Tab::Danger => Panel::Danger,
        };

        let frame = Frame::load(
            &self.state.database,
            &account,
            Section::Projects,
            tab.path(&project.slug, &service.slug),
        )
        .await;

        layout::head(&format!("{} settings", service.name));
        // A copy starts on another node, and a certificate arrives, on
        // their own.
        if matches!(tab, Tab::Network | Tab::Replicas) {
            layout::live();
        }
        let page = crate::features::services::service_settings_page::ServiceSettings {
            project: &project,
            service: &service,
            base: &here,
            tabs: &tabs,
            tab,
            panel,
            error: query.error.as_deref(),
            checked: query.checked.as_deref(),
        };
        let body = crate::shell::texts::language::scoped(account.language, || {
            crate::features::services::service_settings_page::render(&page)
                .render()
                .into_inner()
        });

        Ok(frame.render(body).into_view().into())
    }
}

impl ServiceUiController {
    /// The nodes holding a copy of this service that are too old to read
    /// something its instruction carries, by name, for the form to say.
    async fn holders_older_than(
        &self,
        service: &crate::domain::entities::service::Service,
        reads: fn(Option<&str>) -> bool,
    ) -> UiResult<Vec<String>> {
        let holders: Vec<String> =
            crate::infra::repositories::replicas::of_service(&self.state.database, &service.id)
                .await?
                .into_iter()
                .filter(|replica| !replica.evicted())
                .filter_map(|replica| replica.node_id)
                .collect();
        let mut older: Vec<String> = Vec::new();
        if holders.is_empty() {
            return Ok(older);
        }
        for node in crate::infra::network::all(&self.state.database).await? {
            if !node.is_self
                && holders.contains(&node.id)
                && !reads(node.version.as_deref())
                && !older.contains(&node.name)
            {
                older.push(node.name);
            }
        }
        Ok(older)
    }
}
