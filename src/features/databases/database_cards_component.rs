//! What a managed database's page shows.
//!
//! Cards rather than one block: they fail separately, and an operator
//! reads them one at a time — the name, the certificate, the port, the
//! backup window, and the connection strings.
//!
//! The password is behind a `<details>`: the page is opened to read a
//! state badge far more often than to copy a credential, and a
//! connection string in plain sight is one that ends up in a
//! screenshot. Markup rather than script, so it works with scripting
//! off like everything else here.

use crate::domain::entities::database_user::Access;
use crate::domain::policies::presets;
use crate::domain::policies::{postgres, valkey};
use crate::features::databases::texts::t;
use hypertext::prelude::*;

use crate::domain::entities::database::{Database, Engine};
use crate::shell::components::confirm::{confirm, Confirm};

/// One string, and how to spell the name it uses.
pub struct Choice {
    /// `full` or `short` — what the radio selects and the stylesheet
    /// matches on.
    which: &'static str,
    label: &'static str,
    dsn: String,
}

/// The four strings this database can be reached by, all four rendered.
///
/// ## Why all four, and why the choosing is CSS
///
/// The page must work with scripting off, so the alternative to rendering
/// every string is a round trip to change a radio button. They are four
/// short lines: the markup holds them all and `:has()` shows the chosen
/// one. Nothing is fetched, nothing is built in the browser, and with no
/// JavaScript at all the first one is showing because its radio is checked.
pub struct Strings {
    /// The long name — `orders.db-test.<domain>` — and the short one,
    /// `orders.db-test`. Both resolve in every container of the project;
    /// the long one also resolves in the world's DNS, which is what makes
    /// it the only form an authority could ever sign.
    primary: Vec<Choice>,
    pool: Vec<Choice>,
}

impl Strings {
    /// Built from the certificate's own name list, so every string offered
    /// is one `verify-full` will accept.
    ///
    /// `None` when the database has no name at all, which is a database that
    /// has never been deployed.
    /// **Only what actually verifies.**
    ///
    /// A page that offered a string `verify-full` rejects would be worse
    /// than one that offered none, and there are two ways to produce one:
    ///
    /// - With a public authority, the short names are not on the
    ///   certificate and never can be — nothing outside this node resolves
    ///   them, so there is no challenge for an authority to set. Offering
    ///   the short form there is offering a string that fails.
    /// - On a node with no domain there **is** no long name: nothing to
    ///   derive one from, so the short one is not a convenience, it is the
    ///   only name the database has.
    ///
    /// So the name is a choice only when both spellings work, which is a
    /// node with a domain whose certificate it signs itself. Otherwise
    /// there is one spelling and no group to show.
    pub fn of(row: &Database, names: &[String], signs_here: bool) -> Option<Self> {
        let dsn = |host: &str| row.url_as(&row.admin_user, &row.admin_password, host, signs_here);
        // Longest first is how `certificate_names` orders them: the
        // qualified name, then the bare slug, then slug and project. So the
        // qualified pair is whatever holds a dot past the project, and the
        // short pair is the two-part one — chosen by shape rather than by
        // rebuilding the names here, which would be a second opinion about
        // what this database is called.
        let pool_mark = crate::infra::deploy::hosts::READ_ONLY;
        let is_pool = |name: &&String| {
            name.split('.')
                .next()
                .is_some_and(|first| first.ends_with(pool_mark))
        };
        let parts = |name: &&String| name.split('.').count();

        let primary_short = names
            .iter()
            .filter(|name| !is_pool(name) && parts(name) == 2)
            .min_by_key(|name| name.len())?
            .clone();
        let pool_short = names
            .iter()
            .filter(|name| is_pool(name) && parts(name) == 2)
            .min_by_key(|name| name.len())?
            .clone();

        let long_of = |pool: bool| {
            names
                .iter()
                .find(|name| is_pool(name) == pool && parts(name) > 2)
                .map(|name| dsn(name))
        };
        let offer = |long: Option<String>, short: String| {
            let mut choices = Vec::new();
            if let Some(long) = long {
                choices.push(Choice {
                    which: "full",
                    label: "Long name",
                    dsn: long,
                });
            }
            // The short one only where it is on the certificate, which is
            // where this node signed it.
            if signs_here || choices.is_empty() {
                choices.push(Choice {
                    which: "short",
                    label: "Short name",
                    dsn: short,
                });
            }
            choices
        };

        Some(Self {
            primary: offer(long_of(false), dsn(&primary_short)),
            // An engine with no read-only copies has a pool name that
            // reaches the one copy there is, and a string for it would
            // promise more.
            pool: match row.engine.has_standbys() {
                false => Vec::new(),
                true => offer(long_of(true), dsn(&pool_short)),
            },
        })
    }

    /// Whether the name is a choice at all.
    pub fn names_differ(&self) -> bool {
        self.primary.len() > 1
    }
}

/// One user of the database beside its administrator, as its card shows it.
pub struct UserShown {
    pub id: String,
    pub name: String,
    pub access: Access,
    /// The service whose connection it was made for, by slug.
    pub used_by: Option<String>,
    pub url: Option<String>,
}

/// The users a database has beside its administrator
/// (`docs/connections.md`). One a service connects as goes with that
/// connection, so it has no button here: deleting it under a running
/// service is done by disconnecting, where the page says what stops.
pub fn users_card<'a>(
    here: &'a str,
    users: &'a [UserShown],
    editable: bool,
) -> impl Renderable + 'a {
    let (copy, copied) = (t("Copy"), t("Copied"));
    rsx! {
        <section class="card stack" id="users">
            <div class="split">
                <p class="card-label">(t("Users"))</p>
                @if editable {
                    <a class="btn btn-secondary" href=(format!("{here}/users/new"))>(t("Create user"))</a>
                }
            </div>
            @if users.is_empty() {
                <p class="tile-detail">(t("None. Only its administrator connects."))</p>
            } @else {
                // Not a table: a connection string in a cell makes the
                // table as wide as the string, and the card with it.
                @for user in users {
                    <div class="stack-sm">
                        <div class="split">
                            <p class="item-name">
                                <span class="mono">(&user.name)</span>
                                <span class="tile-detail">(t(user.access.label()))</span>
                                @if let Some(service) = &user.used_by {
                                    <span class="tile-detail">(t("Service "))(service)</span>
                                }
                            </p>
                            @if editable && user.used_by.is_none() {
                                <div>
                                    (confirm(Confirm {
                                        action: &format!("{here}/users/{}/delete", user.id),
                                        label: t("Delete"),
                                        subject: &user.name,
                                        consequence: t("Whatever connects as it stops reaching the database. It cannot be undone."),
                                        ..Confirm::default()
                                    }))
                                </div>
                            }
                        </div>
                        @if let Some(url) = &user.url {
                            <details>
                                <summary>(t("Connection string"))</summary>
                                <div class="dsn-line">
                                    <pre class="dsn-value" data-copy
                                         data-copy-label=(copy) data-copied-label=(copied)>(url)</pre>
                                </div>
                            </details>
                        }
                    </div>
                }
            }
        </section>
    }
}

/// What going back means for a database whose log is not kept: a
/// restore lands on a backup, and the card says so rather than measuring
/// an archive that does not exist.
pub fn backups_only_card() -> impl Renderable {
    rsx! {
        <section class="card stack" id="recovery">
            <div class="split">
                <p class="card-label">(t("Going back"))</p>
                <span class="badge">(t("Backups only"))</span>
            </div>
            <p class="field-hint">(t("A restore goes back to a backup. They are taken on the node's Backup tab."))</p>
        </section>
    }
}

/// What going back means for a cache: nothing, and the card says so before
/// somebody looks for a backup that was never taken.
pub fn cache_card() -> impl Renderable {
    rsx! {
        <section class="card stack" id="recovery">
            <div class="split">
                <p class="card-label">(t("Going back"))</p>
                <span class="badge">(t("Keeps nothing"))</span>
            </div>
            <p class="field-hint">(t("A cache: a restart empties it and no backup includes it."))</p>
        </section>
    }
}

/// What going back means for a database whose primary runs on another
/// node: its log is archived there and its backups are taken there, so
/// an archive measured here would be one that does not exist.
pub fn kept_elsewhere_card(node: &str) -> impl Renderable + '_ {
    rsx! {
        <section class="card stack" id="recovery">
            <div class="split">
                <p class="card-label">(t("Going back"))</p>
                <span class="badge">(t("Kept elsewhere"))</span>
            </div>
            <p class="field-hint">(t("It runs on "))<span class="mono">(node)</span>(t(", which takes its backups. It is restored from there."))</p>
        </section>
    }
}

pub fn window_card<'a>(
    window: &'a crate::infra::backup::Window,
    stuck: Option<crate::infra::repositories::wal_archive::Waiting>,
    // The destination, when the backups leave this machine. It changes
    // what `NoAnchor` *means*: not "there is no backup", which is what
    // this card used to say, but "there is none here" — and with a bucket
    // configured that is the ordinary, healthy state.
    elsewhere: Option<&'a str>,
) -> impl Renderable + 'a {
    use crate::infra::backup::Window;

    rsx! {
        <section class="card stack" id="recovery">
            <div class="split">
                <p class="card-label">(t("Going back"))</p>
                @if stuck.is_some() {
                    <span class="badge badge-danger">
                        <span class="dot dot-danger"></span>(t("Not archiving"))
                    </span>
                } @else {
                @match window {
                    Window::NotKeeping => {
                        <span class="badge">(t("Not kept"))</span>
                    }
                    Window::NoAnchor => {
                        <span class="badge badge-danger">
                            <span class="dot dot-danger"></span>(t("Recovers nothing"))
                        </span>
                    }
                    Window::OnlyTheBackup { .. } => {
                        <span class="badge badge-info">
                            <span class="dot dot-info"></span>(t("The backup only"))
                        </span>
                    }
                    Window::Between { gap: true, .. } => {
                        <span class="badge badge-warning">
                            <span class="dot dot-warning"></span>(t("Broken part way"))
                        </span>
                    }
                    Window::Between { .. } => {
                        <span class="badge badge-success">
                            <span class="dot dot-success"></span>(t("Any minute"))
                        </span>
                    }
                }
                }
            </div>

            @if let Some(waiting) = stuck {
                <p class="form-warning">
                    (t("Postgres has finished "))<span class="mono">(waiting.segments)</span>
                    (t(" segments of its log that the archive has not taken, the oldest at "))
                    <span class="mono">(crate::shell::layouts::layout::exactly(waiting.since.unwrap_or_default()))</span>
                    (t(". The disk fills until this is fixed; the database's log says why."))
                </p>
            }

            @match window {
                Window::NotKeeping => {
                    <p class="field-hint">(t("A restore goes back to a backup. Any minute needs the switch on the node's Backup tab."))</p>
                }
                // The one that looks like it is working.
                Window::NoAnchor => {
                    @if let Some(destination) = elsewhere {
                        <p class="field-hint">(t("The log is kept here. Backups are sent to "))
                            <span class="mono">(destination)</span></p>
                    } @else {
                        <p class="field-hint">(t("There is no backup to start from. Take one on the node's Backup tab."))</p>
                    }
                }
                Window::OnlyTheBackup { at } => {
                    <p class="field-hint">
                        (t("A backup from "))<span class="mono">(crate::shell::layouts::layout::exactly(*at))</span>
                        (t(", and no log after it yet."))
                    </p>
                }
                Window::Between { from, to, gap } => {
                    <p class="field-hint">
                        (t("Any moment between "))<span class="mono">(crate::shell::layouts::layout::exactly(*from))</span>
                        (t(" and "))<span class="mono">(crate::shell::layouts::layout::exactly(*to))</span>
                    </p>
                    // The end of the window is the hole, not the newest
                    // segment: recovery stops there, and everything
                    // archived afterwards is being kept and cannot be
                    // reached.
                    @if *gap {
                        <p class="field-hint">(t("Part of the log is missing, and nothing after it can be restored. A new backup starts over."))</p>
                    }
                }
            }
        </section>
    }
}

pub fn database_card<'a>(
    row: &'a Database,
    replicas: &'a [crate::domain::entities::replica::Replica],
    address: Option<String>,
    memory_limit: Option<u64>,
    // Every name it answers to, from `deploy::certificate_names` — the same
    // list the certificate is built from, so this page cannot offer a string
    // naming something the certificate does not cover.
    names: &'a [String],
    // Whether this node is the one signing. It decides a single parameter,
    // and getting it wrong is a string that fails: `sslrootcert` pointing at
    // an authority that did not sign is as broken as leaving it out when it
    // did.
    signs_here: bool,
    // The port the world reaches it on, when there is one. The strings
    // above are the project's own; this is what makes the sentence under
    // them true rather than a description of the product at some past
    // moment.
    published: Option<u16>,
) -> impl Renderable + 'a {
    // Only once it has an address, which is only once it has been
    // deployed. The names exist from the moment the database does — they
    // are derived from the project and the node's domain — so without this
    // the page would hand out a connection string for something that has
    // never run.
    //
    // The address itself is not shown here: every copy's is in the
    // placement table below, which is where somebody looking for one
    // looks.
    let strings = address
        .as_ref()
        .and_then(|_| Strings::of(row, names, signs_here));
    let copies = replicas.len();
    let standbys = replicas
        .iter()
        .filter(|replica| row.role_of(replica.slot) == postgres::Role::Standby)
        .count();

    rsx! {
        <section class="card stack">
            <div class="split">
                <p class="card-label">(t("Database"))</p>
                <span class="who">
                    (row.engine.label())(" ")(&row.version)
                </span>
            </div>
            <dl class="kv">
                @if row.engine == Engine::Valkey {
                    <dt>(t("Keeps"))</dt>
                    @if row.mode.keeps_data() {
                        <dd>(t("Everything, as a store: a write is on disk within a second"))</dd>
                    } @else {
                        <dd>(t("Nothing, as a cache: a restart empties it"))</dd>
                    }
                    <dt>(t("Holds up to"))</dt>
                    <dd>(
                        memory_limit
                            .map(|limit| format!("{} MB", valkey::maxmemory(row.mode, limit) / (1024 * 1024)))
                            .unwrap_or_default()
                    )</dd>
                } @else {
                    <dt>(t("Database name"))</dt>
                    <dd class="mono">(&row.database_name)</dd>
                }
                <dt>(t("User"))</dt>
                <dd class="mono">(&row.admin_user)</dd>
                <dt>(t("Memory"))</dt>
                <dd>(
                    memory_limit
                        .map(presets::label)
                        .unwrap_or_else(|| t("no ceiling").to_string())
                )</dd>
                <dt>(t("Copies"))</dt>
                <dd>(format!("{copies} ({standbys} read-only)"))</dd>
                // The row has always kept both, and no page said either: a
                // restored copy read exactly like a database made empty.
                // Found on a VM node.
                @if let Some(from) = &row.restored_from {
                    <dt>(t("Restored from"))</dt>
                    <dd class="mono">(from)</dd>
                    <dt>(t("Up to"))</dt>
                    <dd>(
                        row.recovery_target
                            .as_deref()
                            .map(|moment| format!("{moment} UTC"))
                            .unwrap_or_else(|| match row.engine {
                                Engine::Postgres => t("as far as the archived log went").to_string(),
                                _ => t("the moment of the backup").to_string(),
                            })
                    )</dd>
                }
            </dl>
            @if let Some(strings) = &strings {
                (connection_block(strings, published))
            } @else {
                <p class="tile-detail">(t("It has no address yet. A connection string appears once \
                     it has been deployed."))</p>
            }
        </section>
    }
}

/// One string at a time, chosen without a round trip and without a script.
///
/// The string used to be a paragraph, so a browser broke it across lines
/// wherever it liked — and a connection string with a line break in it is a
/// connection string nobody can use. It is a `<pre>` that scrolls now.
///
/// The copy button is **revealed** by the `copy` island rather than
/// rendered: with scripting off a button that cannot copy is a control that
/// lies, and the text is selectable either way.
/// What this database is called.
///
/// **A database always has a name**, unlike a service: a name is how it is
/// reached and how its certificate is verified, and there is no version of
/// this that works without one. So the field is never empty — it starts at
/// what every database had before a name could be chosen,
/// `<service>.<project>.<the node's domain>`, and the operator may put
/// anything there, including a domain that has nothing to do with this
/// machine's.
///
/// The read pool's name is not asked for. It is the primary's with `-ro` in
/// the first label, so one name governs both and there is no second thing
/// to keep in step — see `hosts::pool_name`.
pub fn name_card<'a>(action: &'a str, name: &'a str, pool: &'a str) -> impl Renderable + 'a {
    rsx! {
        <section class="card stack" id="name">
            <p class="card-label">(t("Name"))</p>
            <form method="post" action=(action) class="stack">
                <input id="db-name" name="name" type="text" autocomplete="off"
                       class="mono" value=(name) required>
                <p class="field-hint">
                    (t("The read pool answers at "))<span class="mono">(pool)</span>
                    (t(". Changing the name reissues the certificate."))
                </p>
                <div class="actions">
                    <button class="btn btn-secondary" type="submit">(t("Save name"))</button>
                </div>
            </form>
        </section>
    }
}

/// Where this database's certificate comes from, and how to verify it.
///
/// The same control a service's hostname has and the node's own — one
/// question asked in three places, so it is one form. What a database adds
/// is the other half: with the node signing, a client outside a container
/// has nothing to check against until it holds the authority, so the page
/// hands it over rather than describing it.
pub fn certificate_card<'a>(
    action: &'a str,
    policy: &'a crate::infra::edge::policy::Policy,
    // What the node holds for this name right now. A source without a state
    // is a page saying what was *asked for* and never what happened —
    // which is what sent Jorge to `doctor` to find out whether his
    // certificate had been issued.
    cells: &'a crate::shell::components::node_certificate::CertificateCells,
    acme: bool,
) -> impl Renderable + 'a {
    let signs_here = matches!(
        policy.renew_with,
        crate::infra::edge::policy::RenewWith::SelfSigned
    );
    rsx! {
        <section class="card stack" id="certificate">
            <div class="split">
                <p class="card-label">(t("Certificate"))</p>
                <span class=(cells.badge)>
                    <span class=(cells.dot)></span>(t(cells.word))
                </span>
            </div>

            // The same three facts a service's name shows, because it is
            // the same question about a different name.
            <dl class="kv">
                <dt>(t("Issuer"))</dt>
                <dd>(crate::shell::components::node_certificate::issuer_word(&cells.issuer))</dd>
                <dt>(t("Renews in"))</dt>
                <dd>(&cells.renews)</dd>
            </dl>
            @if !cells.failure.is_empty() {
                <p class="failure">(&cells.failure)</p>
            }

            (crate::shell::components::node_certificate::certificate_source_form(action, policy, acme))
            @if signs_here {
                <p class="field-hint">(t("Clients need this node's authority to verify it. Containers have it at /etc/wabot/ca.crt."))</p>
                <div class="actions">
                    <a class="btn btn-secondary btn-sm" href="/ca.crt" download>
                        (t("Download the authority"))
                    </a>
                </div>
            }
        </section>
    }
}

/// Whether the world can reach this database, and on what port.
///
/// **The number is the node's to choose.** Two databases on one machine
/// cannot share a host port, and asking for one would be asking somebody
/// to remember what every other service on the node already took — the
/// allocator picks the lowest free one out of the node's range and the
/// unique index is what makes that safe.
///
/// Separate from the certificate, because they answer different questions
/// and Jorge named the difference: a certificate makes a name *verifiable*
/// and a port makes the database *reachable*. Until this is on, the name
/// resolves from outside and nothing answers.
pub fn published_card<'a>(
    action: &'a str,
    host_port: Option<u16>,
    name: &'a str,
) -> impl Renderable + 'a {
    rsx! {
        <section class="card stack" id="published">
            <div class="split">
                <p class="card-label">(t("From outside the node"))</p>
                @if host_port.is_some() {
                    <span class="badge badge-success">
                        <span class="dot dot-success"></span>(t("Published"))
                    </span>
                } @else {
                    <span class="badge">(t("Not published"))</span>
                }
            </div>

            @if let Some(port) = host_port {
                <dl class="kv">
                    <dt>(t("Reachable at"))</dt>
                    <dd class="mono">(name)(":")(port.to_string())</dd>
                </dl>
            } @else {
                <p class="field-hint">(t("Publishing opens a port on this node."))</p>
            }

            @if let Some(port) = host_port {
                <div>
                    (confirm(Confirm {
                        action,
                        label: t("Stop publishing"),
                        subject: &format!("{name}:{port}"),
                        consequence: t("Publishing it again gives it another port."),
                        field: Some(("publish", "off")),
                    }))
                </div>
            } @else {
                <form method="post" action=(action)>
                    <input type="hidden" name="publish" value="on">
                    <button class="btn btn-secondary" type="submit">(t("Publish"))</button>
                </form>
            }
        </section>
    }
}

/// One string, in a block that does not break it.
pub fn value<'a>(
    which: &'a str,
    dsn: &'a str,
    copy: &'a str,
    copied: &'a str,
) -> impl Renderable + 'a {
    rsx! {
        // The line is what CSS shows or hides, so the button the island
        // appends belongs to the string beside it rather than to the three
        // that are not on screen — and it sits next to the string instead
        // of on top of the end somebody is reading.
        <div class="dsn-line" data-dsn=(which)>
            <pre class="dsn-value" data-copy
                 data-copy-label=(copy) data-copied-label=(copied)>(dsn)</pre>
        </div>
    }
}

pub fn connection_block(strings: &Strings, published: Option<u16>) -> impl Renderable + '_ {
    // The words the island puts on the button it makes. Passed as data
    // because the script has no language and the account has one — the same
    // rule the badge words follow.
    let (copy, copied) = (t("Copy"), t("Copied"));
    let inner = rsx! {
        <details>
            <summary>(t("Connection string"))</summary>
            <div class="dsn stack-sm">
                // Two groups when there are two questions, one when the
                // name is not a choice — a node with no domain has only
                // the short name, and a public authority can only ever
                // sign the long one.
                <div class="dsn-pick">
                    @if strings.names_differ() {
                        <div class="dsn-group">
                            @for (index, choice) in strings.primary.iter().enumerate() {
                                <label class="check">
                                    @if index == 0 {
                                        <input type="radio" name="dsn-name"
                                               id=(format!("dsn-{}", choice.which)) checked>
                                    } @else {
                                        <input type="radio" name="dsn-name"
                                               id=(format!("dsn-{}", choice.which))>
                                    }
                                    (t(choice.label))
                                </label>
                            }
                        </div>
                    }
                    // The stylesheet shows a string while this is checked,
                    // so it stays when there is nothing to choose it from.
                    @if strings.pool.is_empty() {
                        <input type="radio" name="dsn-target" id="dsn-primary" checked hidden>
                    } @else {
                        <div class="dsn-group">
                            <label class="check">
                                <input type="radio" name="dsn-target" id="dsn-primary" checked>
                                (t("Primary"))
                            </label>
                            <label class="check">
                                <input type="radio" name="dsn-target" id="dsn-pool">
                                (t("Read pool"))
                            </label>
                        </div>
                    }
                </div>

                // Every string that verifies, and the stylesheet shows the
                // chosen one. With no name group there is one spelling, so
                // its radio is the only thing selecting.
                <div class="dsn-values">
                    @for choice in &strings.primary {
                        (value(&format!("primary-{}", choice.which), &choice.dsn, copy, copied))
                    }
                    @for choice in &strings.pool {
                        (value(&format!("pool-{}", choice.which), &choice.dsn, copy, copied))
                    }
                </div>

                // The one line that stops a name being read as a promise —
                // and it has to know whether the port is open, because it
                // said "publishing is not built" for as long as that was
                // true and went on saying it after Jorge published one.
                // A hint that describes the product rather than this
                // database is a hint that goes stale on its own.
                @if let Some(port) = published {
                    <p class="field-hint">
                        (t("From inside the project. From outside, use port "))<span class="mono">(port.to_string())</span>
                    </p>
                } @else {
                    <p class="field-hint">(t("From inside the project. From outside, publish a port below."))</p>
                }
            </div>
        </details>
    }
    .render()
    .into_inner();

    // Rendered first, then wrapped: `rsx!` expands to a closure that
    // captures by move, and nesting one inside the island's would have both
    // wanting the same borrows.
    wabot::ui::hypertext::island(
        "copy",
        &serde_json::json!({}),
        hypertext::Raw::dangerously_create(&inner),
    )
}
