use hypertext::prelude::*;

use crate::domain::entities::allowlist_set::AllowlistSet;
use crate::domain::entities::config_revision::Revision;
use crate::domain::entities::env_group::EnvGroup;
use crate::domain::entities::port::Port;
use crate::domain::entities::project::Project;
use crate::domain::entities::replica::Replica;
use crate::domain::entities::service::Service;
use crate::domain::entities::volume::Volume;
use crate::domain::values::allowlist::Allowlist;
use crate::features::databases::database_cards_component;
use crate::features::services::service_push_component::Push;
use crate::features::services::service_tabs_component::{service_tabs, ServicePlace};
use crate::features::services::texts::t;
use crate::features::services::{
    service_placement_component, service_ports_component, service_push_component,
    service_redirects_component,
};
use crate::infra::edge::policy::Policy;
use crate::infra::network::errand::Record;
use crate::infra::network::Node;
use crate::shell::components::allowlist_field;
use crate::shell::components::confirm::{confirm, Confirm};
use crate::shell::components::node_certificate::{source_word, CertificateCells};
use crate::shell::layouts::layout;

/// Which tab of a service's settings a page is showing.
///
/// **One URL each**, rather than one page that hides and shows with
/// script. A tab can be linked, opened in another window and read with
/// scripting off, and the page sends only the sections it is showing —
/// which is the actual cause of the scroll this replaced. Twelve sections
/// in a column meant the way to reach the last one was to know it was
/// there.
///
/// The set depends on the kind, and not as a courtesy: a managed database
/// has no image, no tag and no environment — the node writes all three
/// from the engine's row — and no ports, edges or certificates of the sort
/// this console serves, because Postgres speaks its own protocol on a
/// published port. Offering it those tabs would be offering five empty
/// pages. A tab it does not have is redirected rather than rendered
/// blank, so a hand-typed URL lands somewhere real.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Image,
    Database,
    Environment,
    Resources,
    Network,
    Access,
    Storage,
    Replicas,
    Logs,
    Danger,
}

impl Tab {
    /// The path segment. Not translated: it is a URL, and a URL that
    /// changes with the reader's language is one that cannot be shared.
    pub fn slug(self) -> &'static str {
        match self {
            Tab::Image => "image",
            Tab::Database => "database",
            Tab::Environment => "environment",
            Tab::Resources => "resources",
            Tab::Network => "network",
            Tab::Access => "access",
            Tab::Storage => "storage",
            Tab::Replicas => "replicas",
            Tab::Logs => "logs",
            Tab::Danger => "danger",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Image => t("Image"),
            Tab::Database => t("Database"),
            Tab::Environment => t("Environment"),
            Tab::Resources => t("Resources"),
            Tab::Network => t("Ports and names"),
            Tab::Access => t("Who may connect"),
            Tab::Storage => t("Storage"),
            Tab::Replicas => t("Replicas"),
            Tab::Logs => t("Log retention"),
            Tab::Danger => t("Danger"),
        }
    }

    pub fn parse(slug: &str) -> Option<Self> {
        [
            Tab::Image,
            Tab::Database,
            Tab::Environment,
            Tab::Resources,
            Tab::Network,
            Tab::Access,
            Tab::Storage,
            Tab::Replicas,
            Tab::Logs,
            Tab::Danger,
        ]
        .into_iter()
        .find(|tab| tab.slug() == slug)
    }

    /// The tabs this service has, in the order they are shown.
    pub fn of(service: &Service) -> Vec<Tab> {
        // One copy, on the node that made it, and named in its own place:
        // no image, no environment, no ports to add and nowhere to move it.
        if service.kind.is_store() {
            let mut tabs = vec![Tab::Resources];
            if service.is_ours() {
                tabs.push(Tab::Access);
            }
            tabs.extend([Tab::Logs, Tab::Danger]);
            return tabs;
        }
        let mut tabs = match service.kind.is_managed() {
            true => vec![Tab::Database, Tab::Resources],
            false => vec![
                Tab::Image,
                Tab::Environment,
                Tab::Resources,
                Tab::Network,
                Tab::Storage,
            ],
        };
        // Where the copies go is a decision only the node that placed
        // them can make. A service that arrived on an errand has none to
        // offer, so the tab would be a page with nothing on it. Who may
        // connect is the same: the owner's list travels with its names.
        if service.is_ours() {
            let after = match service.kind.is_managed() {
                true => Tab::Database,
                false => Tab::Network,
            };
            if let Some(at) = tabs.iter().position(|tab| *tab == after) {
                tabs.insert(at + 1, Tab::Access);
            }
            tabs.push(Tab::Replicas);
        }
        // **Including a database.** This was gated to plain containers
        // because the logs section happened to sit inside the branch that
        // also held the image, the tag and the environment — three things
        // the node writes for a database. Timestamping is not one of them:
        // `try_deploy` reads `service.log_timestamps` for every kind and
        // hands containerd the same `binary://` either way, so the setting
        // already worked and only the page withheld it.
        tabs.push(Tab::Logs);
        tabs.push(Tab::Danger);
        tabs
    }

    /// Where a save on this tab comes back to.
    pub fn path(self, project: &str, service: &str) -> String {
        format!(
            "/projects/{project}/services/{service}/settings/{}",
            self.slug()
        )
    }
}

/// One tab's worth, and only that tab's.
///
/// Three of the eight need nothing but the service, so they are units:
/// what they draw is a form over columns the row already carries. The
/// other five name exactly what they read, which is what stopped the
/// handler fetching all of it for whichever one was asked for.
pub enum Panel {
    Database {
        /// The first name it answers to. `None` before it has one, which
        /// is the state between creation and the first deployment.
        name: Option<String>,
        /// Where each of the three forms posts, in the order they are
        /// drawn.
        actions: (String, String, String),
        /// Both or neither: the card needs the policy to say what would
        /// renew it and the cells to say what is installed, and one
        /// without the other is a card that can only be half wrong.
        certificate: Option<(Policy, CertificateCells)>,
        host_port: Option<u16>,
        acme: bool,
    },
    Image {
        push: Option<Push>,
        /// Where the push tokens are, which is the project's page and not
        /// this one.
        project_settings: String,
        /// The nodes holding a copy whose version runs the image's own
        /// command whatever this one says.
        ignored_by: Vec<String>,
    },
    Logs {
        ignored_by: Vec<String>,
    },
    Access {
        allowlist: Allowlist,
        admitted: Allowlist,
        sets: Vec<(AllowlistSet, bool)>,
        shared_at: String,
        /// The nodes serving its names that would ignore the list, and so
        /// are not given them while it is not everyone.
        withheld: Vec<String>,
        /// Why the kernel's rules could not be written, the last time.
        refused: Option<String>,
    },
    Environment {
        env_text: String,
        history: Vec<Revision>,
        groups: Vec<(EnvGroup, bool)>,
        shared_at: String,
        connections: Vec<ConnectionShown>,
    },
    Resources,
    Storage {
        volumes: Vec<Volume>,
        add: String,
    },
    Network {
        ports: Vec<Port>,
        /// Per port: its id, the name, what is installed and what would
        /// renew it. Read once for the page rather than per hostname.
        certificates: Vec<(String, String, CertificateCells, Policy)>,
        /// The names with a certificate from a real authority, so the
        /// "on the way" badge is hidden for the ones that have arrived.
        secured: std::collections::BTreeSet<String>,
        domain: Option<String>,
        /// Where a new port posts, and where removing one does.
        add: String,
        /// The nodes that could answer for a name, those that were asked,
        /// and the instructions still waiting to be collected.
        public_nodes: Vec<Node>,
        serving: Vec<(String, String)>,
        orders: Vec<Record>,
        redirects: Vec<(
            crate::domain::entities::redirect::Redirect,
            CertificateCells,
        )>,
        /// Where a redirect is made; `None` when the service has no name to
        /// send one to, or is not this node's to change.
        add_redirect: Option<String>,
        remove_redirect: String,
    },
    Replicas {
        placements: Vec<Replica>,
        nodes: Vec<Node>,
        silent: Vec<String>,
        queued: Vec<String>,
        /// The slot of a database's primary, whose node is not offered.
        primary: Option<u32>,
    },
    Danger,
}

/// What the service holds of a database or a bucket, as its tab lists it.
pub struct ConnectionShown {
    pub id: String,
    /// The database, or the store and its bucket.
    pub to: String,
    /// The user or the key made for it, and what that may do.
    pub as_whom: String,
    /// `PG_URL ← url`, one per variable.
    pub variables: Vec<String>,
}

pub struct ServiceSettings<'a> {
    pub project: &'a Project,
    pub service: &'a Service,
    /// The service's own path, which every form on every tab posts under.
    pub base: &'a str,
    pub tabs: &'a [Tab],
    pub tab: Tab,
    pub panel: Panel,
    pub error: Option<&'a str>,
    pub checked: Option<&'a str>,
}

pub fn render<'a>(page: &'a ServiceSettings<'a>) -> impl Renderable + 'a {
    let (project, service, base) = (page.project, page.service, page.base);
    rsx! {
        <h1>(&service.name)</h1>
        // Reaching this page at all takes the right to deploy, so the
        // tab it is under is always offered.
        (service_tabs(&project.slug, service, true, ServicePlace::Settings))

        // Links, not buttons and not script: each tab is a page.
        // `aria-current` rather than only a class, because "which one am I
        // on" is the whole information a tab bar carries and a colour is
        // not available to everybody reading it.
        <nav class="tabs" aria-label=(t("Settings"))>
            @for entry in page.tabs {
                @if *entry == page.tab {
                    <a href=(entry.path(&project.slug, &service.slug))
                       class="tab active" aria-current="page">(entry.label())</a>
                } @else {
                    <a href=(entry.path(&project.slug, &service.slug))
                       class="tab">(entry.label())</a>
                }
            }
        </nav>

        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        @if let Some(message) = page.checked {
            <p class="note">(message)</p>
        }

        @match &page.panel {
            // A managed database has no image to point at, no tag to watch
            // and no environment to edit: the node writes all three from
            // the engine's row, and a form here would be one whose value
            // the next deployment overwrites. What is left to choose is
            // the size.
            Panel::Database { name, actions, certificate, host_port, acme } => {
                @if let Some(name) = name {
                    (database_cards_component::name_card(
                        &actions.0, name, &crate::infra::deploy::hosts::pool_name(name)))
                }
                @if let Some((policy, cells)) = certificate {
                    (database_cards_component::certificate_card(&actions.1, policy, cells, *acme))
                }
                @if let Some(name) = name {
                    (database_cards_component::published_card(&actions.2, *host_port, name))
                }
            }
            Panel::Image { push, project_settings, ignored_by } => {
                // **The image first, then what happens on a push.** The
                // tracking form used to be above, so the tab opened on a
                // rule about pushes before saying what the service runs.
                // Asked for in this order by Jorge.
                <section class="stack" id="image">
                    <p class="card-label">(t("Image"))</p>
                    // The form that did not exist. A service was pinned to
                    // whatever it was created with, and this card's own
                    // push example told people to "point the service at
                    // this reference" with nothing to point it with.
                    // Reported by Jorge.
                    <form method="post" action=(format!("{base}/image")) class="card stack">
                        <input id="service-image" name="image" type="text" autocomplete="off"
                               class="mono" value=(&service.image)
                               placeholder="docker.io/library/nginx:alpine">
                        <p class="field-hint">(t("Empty waits for a push to its own repository."))</p>
                        <div class="actions">
                            <button type="submit">(t("Save image"))</button>
                        </div>
                    </form>
                </section>

                <section class="stack" id="process">
                    <p class="card-label">(t("Command"))</p>
                    <form method="post" action=(format!("{base}/process")) class="card stack">
                        <label for="service-command">(t("Command"))</label>
                        <input id="service-command" name="command" type="text" autocomplete="off"
                               class="mono" placeholder=(t("the image's own"))
                               value=(service.command.as_ref().map(ToString::to_string).unwrap_or_default())>
                        <p class="field-hint">(t("Replaces the image's CMD."))</p>
                        <label for="service-entrypoint">(t("Entrypoint"))</label>
                        <input id="service-entrypoint" name="entrypoint" type="text" autocomplete="off"
                               class="mono" placeholder=(t("the image's own"))
                               value=(service.entrypoint.as_ref().map(ToString::to_string).unwrap_or_default())>
                        <p class="field-hint">(t("Replaces the image's ENTRYPOINT, and its CMD no longer runs."))</p>
                        <p class="field-hint">(t("No shell runs it. For one: sh -c \"the line\"."))</p>
                        @if !ignored_by.is_empty() {
                            <p class="note">(t("Too old to read this, and running the image's own command until updated to "))(crate::infra::network::errand::COMMANDS_SINCE)
                                 (t(" or later: "))<span class="mono">(ignored_by.join(", "))</span></p>
                        }
                        <p class="field-hint">(t("Saving redeploys the service. Empty runs what the \
                             image says."))</p>
                        <div class="actions">
                            <button type="submit">(t("Save command"))</button>
                        </div>
                    </form>
                </section>

                <section class="stack" id="releases">
                    <p class="card-label">(t("Automatic deployment"))</p>
                    (wabot::ui::hypertext::island_bare("fields", rsx! {
                    <form method="post" action=(format!("{base}/tracking")) class="card stack">
                        // The switch before the field it governs: the tag
                        // only means anything once a push is allowed to
                        // deploy, and the form read the other way round.
                        <label class="check">
                            // `checked="false"` checks it. This box read as
                            // on whatever the row said, and saving the form
                            // then turned it on for real.
                            @if service.auto_deploy {
                                <input type="checkbox" name="auto_deploy" value="1" checked>
                            } @else {
                                <input type="checkbox" name="auto_deploy" value="1">
                            }
                            (t("Deploy a push automatically"))
                        </label>
                        <p class="field-hint">(t("Otherwise a push waits to be deployed by hand."))</p>

                        <div class="stack" data-when="auto_deploy">
                        <label for="track_tag">(t("Tag to watch"))</label>
                        <input id="track_tag" name="track_tag" type="text" autocomplete="off" class="mono"
                               value=(service.track_tag.clone().unwrap_or_default())
                               placeholder="latest">
                        <p class="field-hint">(t("* is any tag."))</p>
                        </div>
                        <div class="actions">
                            <button type="submit">(t("Save"))</button>
                        </div>
                    </form>
                    }))

                    // What to type, on the page that decides what a push
                    // does. The service's own page has the whole sequence
                    // behind a disclosure; this is the one command, with
                    // the name in full, because the question here is "what
                    // do I push to".
                    (service_push_component::push_target(push, project_settings))
                </section>
            }
            Panel::Access { allowlist, admitted, sets, shared_at, withheld, refused } => {
                <section class="stack" id="access">
                    <p class="card-label">(t("Who may connect"))</p>
                    // What the edge and the kernel enforce is the union, so
                    // the sentence is about the union: a service whose own
                    // lines are empty is not closed while a list it uses
                    // has some.
                    (allowlist_field::state(admitted))
                    @if sets.is_empty() {
                        <p class="tile-detail">(t("Lines several services share go in "))
                            <a href=(shared_at)>(t("shared lists"))</a>"."</p>
                    } @else {
                        <form method="post" action=(format!("{base}/allowlist-sets"))
                              class="card stack" id="allowlist-sets">
                            <p class="card-label">(t("Shared lists"))</p>
                            @for (set, chosen) in sets {
                                <label class="check">
                                    @if *chosen {
                                        <input type="checkbox" name=(format!("list-{}", set.id)) value="1" checked>
                                    } @else {
                                        <input type="checkbox" name=(format!("list-{}", set.id)) value="1">
                                    }
                                    <span class="mono">(&set.name)</span>
                                    <span class="tile-detail">(
                                        set.list.entries().iter()
                                            .map(|entry| entry.address())
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    )</span>
                                </label>
                            }
                            <div class="actions">
                                <button type="submit">(t("Save lists"))</button>
                            </div>
                        </form>
                    }
                    <form method="post" action=(format!("{base}/allowlist")) class="card stack">
                        (allowlist_field::field("allowlist", "allowlist", t("Its own addresses and ranges"),
                            allowlist))
                        @if service.kind.is_database() {
                            <p class="field-hint">(t("For its published port. Services of this project always reach it."))</p>
                        } @else {
                            <p class="field-hint">(t("For all its names and published ports, at once."))</p>
                        }
                        <p class="field-hint">(t("On a published port, connections already open stay open."))</p>
                        @if let Some(reason) = refused {
                            <p class="note">(t("The kernel's rules could not be written, so SSH and \
                                 published ports are not guarded: "))<span class="mono">(reason)</span></p>
                        }
                        (allowlist_field::always_let_in())
                        @if !withheld.is_empty() {
                            <p class="note">(t("These nodes are too old to read this list, so its names are not served there:"))" "
                                 <span class="mono">(withheld.join(", "))</span></p>
                        }
                        <div class="actions">
                            <button type="submit">(t("Save"))</button>
                        </div>
                    </form>
                </section>
            }
            Panel::Logs { ignored_by } => {
                <section class="stack" id="logs">
                    <p class="card-label">(t("Logs"))</p>
                    (wabot::ui::hypertext::island_bare("fields", rsx! {
                    <form method="post" action=(format!("{base}/log-timestamps")) class="card stack">
                        <label class="check">
                            @if service.log_timestamps {
                                <input type="checkbox" name="log_timestamps" value="1" checked>
                            } @else {
                                <input type="checkbox" name="log_timestamps" value="1">
                            }
                            (t("Timestamp every line, and mark which stream it came from"))
                        </label>
                        // The price of a switch is invisible until somebody
                        // goes looking for history that is no longer there,
                        // so the figures, measured on a node, are here.
                        <ul class="field-hint" data-when="log_timestamps">
                            <li>(t("Memory: 0.3 MB per copy. top shows 8 MB, nearly all of it shared."))</li>
                            <li>(t("Disk: 28 bytes per line, so the same space keeps about a sixth fewer lines."))</li>
                            <li>(t("Lines it cannot write are lost."))</li>
                        </ul>
                        <p class="field-hint">(t("Applies at the next deployment."))</p>
                        @if !ignored_by.is_empty() {
                            <p class="note">(t("Too old to read this, and keeping their own log settings until updated to "))(crate::infra::network::errand::LOG_SETTINGS_SINCE)
                                 (t(" or later: "))<span class="mono">(ignored_by.join(", "))</span></p>
                        }

                        <label for="log_budget">(t("Keep at most"))</label>
                        <input id="log_budget" name="log_budget" type="text" autocomplete="off"
                               class="mono"
                               placeholder=(t("two rotations"))
                               value=(service.log_budget
                                   .map(crate::domain::policies::presets::size_field)
                                   .unwrap_or_default())>
                        <p class="field-hint">(t("Per copy, oldest dropped first. Empty keeps two rotations, at most 24 MB."))" "
                            (t("The node's own limit still applies."))</p>
                        <div class="actions">
                            <button type="submit">(t("Save"))</button>
                        </div>
                    </form>
                    }))
                </section>
            }
            Panel::Environment { env_text, history, groups, shared_at, connections } => {
                <section class="stack" id="connections">
                    <div class="split">
                        <p class="card-label">(t("Connections"))</p>
                        <a class="btn btn-secondary" href=(format!("{base}/connections/new"))>(t("Connect"))</a>
                    </div>
                    @if connections.is_empty() {
                        <p class="tile-detail">(t("None. A connection gives it a database or a bucket of the project, with a user or a key of its own."))</p>
                    } @else {
                        <div class="card scroll-x">
                            <table>
                                <tbody>
                                    @for held in connections {
                                        <tr>
                                            <td class="mono">(&held.to)</td>
                                            <td class="tile-detail">(&held.as_whom)</td>
                                            <td class="tile-detail mono">(held.variables.join(", "))</td>
                                            <td>
                                                (confirm(Confirm {
                                                    action: &format!("{base}/connections/{}/delete", held.id),
                                                    label: t("Disconnect"),
                                                    subject: &held.to,
                                                    consequence: t("Its user or key there is deleted at once, so the service stops reaching it now."),
                                                    ..Confirm::default()
                                                }))
                                            </td>
                                        </tr>
                                    }
                                </tbody>
                            </table>
                        </div>
                    }
                </section>

                <section class="stack" id="env-groups">
                    <p class="card-label">(t("Shared groups"))</p>
                    @if groups.is_empty() {
                        <p class="tile-detail">(t("Variables several services share go in "))
                            <a href=(shared_at)>(t("shared groups"))</a>"."</p>
                    } @else {
                        <form method="post" action=(format!("{base}/env-groups")) class="card stack">
                            @for (group, chosen) in groups {
                                <label class="check">
                                    @if *chosen {
                                        <input type="checkbox" name=(format!("group-{}", group.id)) value="1" checked>
                                    } @else {
                                        <input type="checkbox" name=(format!("group-{}", group.id)) value="1">
                                    }
                                    <span class="mono">(&group.name)</span>
                                    <span class="tile-detail mono">(
                                        group.env.keys().cloned().collect::<Vec<_>>().join(", ")
                                    )</span>
                                </label>
                                @if *chosen {
                                    @let overridden: Vec<&String> = group.env.keys()
                                        .filter(|key| service.env.contains_key(*key))
                                        .collect();
                                    @if !overridden.is_empty() {
                                        <p class="field-hint">(t("Set below as well, so the service's own \
                                             value is the one it gets: "))<span class="mono">(
                                            overridden.iter().map(|key| key.as_str()).collect::<Vec<_>>().join(", ")
                                        )</span></p>
                                    }
                                }
                            }
                            <p class="field-hint">(t("The service's own variables win."))</p>
                            <div class="actions">
                                <button type="submit">(t("Save groups"))</button>
                            </div>
                        </form>
                    }
                </section>

                <section class="stack" id="environment">
                    <p class="card-label">(t("Its own variables"))</p>
                    <form method="post" action=(format!("{base}/env")) class="card stack">
                        <textarea name="env" autocomplete="off" rows="6" class="mono whole-lines"
                                  placeholder="KEY=value">(env_text)</textarea>
                        <p class="field-hint">(t("Saving redeploys the service."))</p>
                        <div class="actions">
                            <button type="submit">(t("Save environment"))</button>
                        </div>
                    </form>

                    @if history.len() > 1 {
                        <table>
                            <tbody>
                                @for revision in history.iter().skip(1) {
                                    <tr>
                                        // **What restoring this would
                                        // leave.** The row said only how
                                        // many values there were and the
                                        // raw word `edit`, so choosing
                                        // between two revisions meant
                                        // guessing — and the button
                                        // replaces the running
                                        // environment. Reported by Jorge.
                                        //
                                        // A `<details>` rather than a
                                        // second page: it is native, so it
                                        // opens with scripting off, and it
                                        // keeps a long history readable.
                                        // The values are shown in full
                                        // because the textarea above
                                        // already shows the current ones
                                        // that way — hiding only the old
                                        // ones would protect nothing.
                                        <td class="tile-detail">
                                            <details>
                                                <summary>
                                                    <span class="mono">(layout::exactly(revision.created_at))</span>
                                                    (" · ")
                                                    @if revision.env.len() == 1 {
                                                        (t("1 value"))
                                                    } @else {
                                                        (revision.env.len())(t(" values"))
                                                    }
                                                    (" · ")
                                                    @if revision.reason == "revert" {
                                                        (t("restored"))
                                                    } @else if revision.reason == "create" {
                                                        (t("created"))
                                                    } @else {
                                                        (t("edited"))
                                                    }
                                                </summary>
                                                @if revision.env.is_empty() {
                                                    <p>(t("No values — restoring this clears the environment."))</p>
                                                } @else {
                                                    <pre class="mono">(
                                                        revision.env.iter()
                                                            .map(|(key, value)| format!("{key}={value}"))
                                                            .collect::<Vec<_>>()
                                                            .join("\n")
                                                    )</pre>
                                                }
                                            </details>
                                        </td>
                                        <td>
                                            <form method="post"
                                                  action=(format!("{base}/env/{}/revert", revision.id))>
                                                <button class="btn btn-ghost btn-sm"
                                                        type="submit">(t("Restore"))</button>
                                            </form>
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                    }
                </section>
            }
            // What a container may take, for every kind of service.
            //
            // The memory half used to be a database's alone, because that
            // is where presets were invented — and a plain container could
            // take the machine's memory with nothing on any page to stop
            // it. The column was always on `service`; only the form was
            // not.
            //
            // The section carries the id, because the id is where a save
            // comes back to. The memory field's own was `memory` too, and
            // two elements with one id is a fragment that lands on
            // whichever the browser finds first.
            Panel::Resources => {
                <section class="stack" id="memory">
                    <p class="card-label">(t("Resources"))</p>
                    <form method="post" action=(format!("{base}/memory")) class="card stack">
                        <label for="memory-size">(t("Memory"))</label>
                        // A preset for a managed engine, because the number
                        // also sets the engine's own arithmetic; anything
                        // else takes a size.
                        @if service.kind.is_managed() {
                            <select id="memory-size" name="memory">
                                // The size it has stays on the list even under
                                // the floor: a select missing its value lands on
                                // the first rung, and the next save would shrink it.
                                @for rung in crate::domain::policies::presets::LADDER.into_iter().filter(|rung| {
                                    *rung >= match service.kind.is_store() {
                                        true => crate::domain::policies::garage::FLOOR,
                                        false => service.kind.engine().map_or(0, |engine| engine.floor()),
                                    } || Some(*rung) == service.memory_limit
                                }) {
                                    @if Some(rung) == service.memory_limit {
                                        <option value=(rung.to_string()) selected>(
                                            crate::domain::policies::presets::label(rung)
                                        )</option>
                                    } @else {
                                        <option value=(rung.to_string())>(
                                            crate::domain::policies::presets::label(rung)
                                        )</option>
                                    }
                                }
                            </select>
                        } @else {
                            <input id="memory-size" name="memory" type="text"
                                   list="memory-sizes" autocomplete="off" required
                                   value=(service.memory_limit
                                       .map(crate::domain::policies::presets::size_field)
                                       .unwrap_or_default())>
                            <datalist id="memory-sizes">
                                @for rung in crate::domain::policies::presets::LADDER {
                                    <option value=(
                                        crate::domain::policies::presets::size_field(rung)
                                    )></option>
                                }
                            </datalist>
                        }
                        @if service.kind.is_managed() {
                            <p class="field-hint">(t("Sizes the engine too, at the next deployment."))</p>
                        } @else {
                            <p class="field-hint">(t("Like 512 MB or 1.5 GB. Over it, the kernel kills the container."))</p>
                        }

                        <label for="cpu-size">(t("CPU"))</label>
                        <input id="cpu-size" name="cpu" type="text"
                               list="cpu-sizes" autocomplete="off" required
                               value=(service.cpu_millicores
                                   .map(crate::domain::policies::presets::cores_field)
                                   .unwrap_or_default())>
                        <datalist id="cpu-sizes">
                            @for rung in crate::domain::policies::presets::CPU_LADDER {
                                <option value=(
                                    crate::domain::policies::presets::cores_field(rung)
                                )></option>
                            }
                        </datalist>
                        <p class="field-hint">(t("Cores, like 0.5, or 500m. Over it, the container runs slower."))</p>
                        @if service.cpu_millicores.is_none() {
                            <p class="field-hint">(t("It has no ceiling yet. Saving needs one."))</p>
                        }

                        <label for="disk-size">(t("Disk"))</label>
                        <input id="disk-size" name="disk" type="text"
                               autocomplete="off"
                               placeholder=(t("no ceiling"))
                               value=(service.disk_limit
                                   .map(crate::domain::policies::presets::label)
                                   .unwrap_or_default())>
                        <p class="field-hint">(t("Reserved, not enforced: a copy can write past it."))</p>
                        <div class="actions">
                            <button type="submit">(t("Save"))</button>
                        </div>
                    </form>
                </section>
            }
            Panel::Network {
                ports, certificates, secured, domain, add, public_nodes, serving, orders,
                redirects, add_redirect, remove_redirect,
            } => {
                <section class="stack" id="ports">
                    <div class="split">
                        <p class="card-label">(t("Exposed ports"))</p>
                        <a class="btn btn-secondary" href=(format!("{add}/new"))>(t("Add port"))</a>
                    </div>
                    @if ports.is_empty() {
                        <p class="tile-detail">(t("This service exposes no port."))</p>
                    } @else {
                        <table>
                            <thead>
                                <tr>
                                    <th>(t("Port"))</th>
                                    <th>(t("Type"))</th>
                                    <th>(t("Reachable at"))</th>
                                    <th>(t("Certificate"))</th>
                                    <th></th>
                                </tr>
                            </thead>
                            <tbody>
                                @for port in ports {
                                    @let kind = match (port.host_port.is_some(),
                                                       port.hostname.is_some()) {
                                        (true, true) => t("HTTPS · TCP"),
                                        (false, true) => t("HTTPS"),
                                        (true, false) => t("TCP"),
                                        (false, false) => t("internal"),
                                    };
                                    @let certificate = certificates
                                        .iter()
                                        .find(|(id, ..)| id == &port.id);
                                    <tr>
                                        <td class="mono">(port.container_port)</td>
                                        <td>(kind)</td>
                                        <td class="mono reach">
                                            <span>(service_ports_component::reachable_at(port, domain.as_deref()))</span>
                                            @if let Some(hostname) = &port.hostname {
                                                @if !secured.contains(hostname) {
                                                    <span class="badge badge-info">
                                                        <span class="dot dot-info dot-pulse"></span>
                                                        (t("Certificate on the way"))
                                                    </span>
                                                }
                                            }
                                        </td>
                                        <td>
                                            @if let Some((_, _, cells, policy)) = certificate {
                                                <span class=(cells.badge)>
                                                    <span class=(cells.dot)></span>
                                                    <span>(t(cells.word))</span>
                                                </span>
                                                <span class="tile-detail">(
                                                    source_word(&policy.renew_with)
                                                )</span>
                                            } @else {
                                                <span class="tile-detail">("—")</span>
                                            }
                                        </td>
                                        <td>
                                            (confirm(Confirm {
                                                action: &format!("{add}/{}/delete", port.id),
                                                label: t("Remove"),
                                                subject: &format!("{} {}", t("Port"), port.container_port),
                                                consequence: t("Whatever reaches the service through it is cut off, and the service is deployed again."),
                                                ..Confirm::default()
                                            }))
                                        </td>
                                    </tr>
                                    @if let Some((_, _, cells, _)) = certificate {
                                        @if !cells.failure.is_empty() {
                                            <tr class="port-detail">
                                                <td colspan="5">
                                                    <p class="failure">(&cells.failure)</p>
                                                </td>
                                            </tr>
                                        }
                                    }
                                }
                            </tbody>
                        </table>
                    }
                </section>

                (service_redirects_component::redirects_card(
                    redirects, add_redirect.as_deref(), remove_redirect))

                @if service.is_ours() && !public_nodes.is_empty()
                    && ports.iter().any(|port| port.hostname.is_some()) {
                    <section class="stack" id="edges">
                        <p class="card-label">(t("Nodes that expose the service"))</p>
                        <div class="card stack">
                            @for port in ports {
                                @if let Some(hostname) = &port.hostname {
                                    (service_placement_component::served_by_form(
                                        project, service, hostname, public_nodes, serving, orders))
                                }
                            }
                            <p class="field-hint">(t("Only nodes with a public address that agreed to serve names."))</p>
                        </div>
                    </section>
                }
            }
            Panel::Storage { volumes, add } => {
                <section class="stack" id="volumes">
                    <div class="split">
                        <p class="card-label">(t("Volumes"))</p>
                        <a class="btn btn-secondary" href=(format!("{add}/new"))>(t("Add volume"))</a>
                    </div>
                    @if volumes.is_empty() {
                        <p class="tile-detail">(t("No volumes: every deployment starts from the image and loses what was written."))</p>
                    } @else {
                        <table>
                            <thead>
                                <tr>
                                    <th>(t("Path in the container"))</th>
                                    <th>(t("Name"))</th>
                                    <th></th>
                                </tr>
                            </thead>
                            <tbody>
                                @for volume in volumes {
                                    <tr>
                                        <td class="mono">(&volume.path)</td>
                                        <td class="mono">(&volume.name)</td>
                                        <td>
                                            <form method="post"
                                                  action=(format!("{add}/{}/delete", volume.id))>
                                                <button class="btn btn-ghost btn-sm"
                                                        type="submit">
                                                    (t("Stop keeping"))
                                                </button>
                                            </form>
                                        </td>
                                    </tr>
                                }
                            </tbody>
                        </table>
                        <p class="field-hint">(t("Its files stay on disk until the service is deleted."))</p>
                    }
                </section>
            }
            Panel::Replicas { placements, nodes, silent, queued, primary } => {
                @if service.is_ours() {
                    (service_placement_component::placement_card(
                        project, service, placements, nodes, silent, queued, *primary))
                }
            }
            Panel::Danger => {
                <section class="card stack">
                    <p class="card-label">(t("Danger zone"))</p>
                    @if service.kind.is_store() {
                        <p class="tile-detail">(t("Deletes its buckets, their files and their keys."))</p>
                    } @else if service.kind.is_managed() {
                        <p class="tile-detail">(t("Deletes its data and its read-only copies."))</p>
                    } @else {
                        <p class="tile-detail">(t("Deletes its volumes. Its images stay in the registry."))</p>
                    }
                    <form method="post" action=(format!("{base}/delete")) class="stack">
                        <label for="confirm">(t("Type the name to confirm: "))(&service.slug)</label>
                        <input id="confirm" name="confirm" type="text" autocomplete="off"
                               class="mono" required placeholder=(&service.slug)>
                        @if service.kind.is_store() {
                            <button class="btn btn-danger" type="submit">(t("Delete store and its buckets"))</button>
                        } @else if service.kind.is_managed() {
                            <button class="btn btn-danger" type="submit">(t("Delete database and its data"))</button>
                        } @else {
                            <button class="btn btn-danger" type="submit">(t("Delete service"))</button>
                        }
                    </form>
                </section>
            }
        }
    }
}
