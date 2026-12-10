//! Nodes that know about each other, and who may configure whom.
//!
//! ## Directed authority, not agreement
//!
//! Several nodes sharing a configuration usually means consensus, and
//! consensus is more machinery than this product should carry. It is
//! also the wrong question. A node does not need to agree with its
//! peers about the world; it needs to know **which of them it takes
//! instructions from**.
//!
//! So every relationship is one-way. A node grants authority; the
//! holder sends errands. Two nodes that granted each other nothing
//! cannot affect each other, and nothing has to be reconciled because
//! nothing is shared. See migration `0015`.
//!
//! ## What is here and what is not
//!
//! The model, and enrolment on top of it: a public node mints a token
//! ([`enrolment`], [`token`]), somebody carries it to a private node,
//! and `join` writes the grant and calls back ([`api`]). Nothing is
//! dialled — an errand has no way to travel until the overlay exists,
//! which is the next phase. See `docs/network.md`.
//!
//! ## Private is a consequence, not a category
//!
//! A public node offers to answer for names, which takes an address the
//! internet can dial *and* a node willing to use it. A private node is
//! one that does not offer it — because it cannot, or because it would
//! rather not. See [`capability`].
//!
//! [`Kind`] is still derived rather than trusted, and the property that
//! matters is unchanged: a node can only ever **reduce** what it claims.
//! Offering `Edge` requires the endpoint, so no setting can make a node
//! look reachable when it is not.

pub mod api;
pub mod call;
pub mod capability;
pub mod collect;
pub mod enrolment;
pub mod errand;
pub mod join;
pub mod keys;
pub mod lan;
pub mod overlay;
pub mod port;
pub mod repair;
pub mod roster;
pub mod token;
pub mod tunnel;

use serde::{Deserialize, Serialize};
use wabot::sqlite::rusqlite::{OptionalExtension, Row};
use wabot::sqlite::{SqliteDatabase, SqliteResult};

use crate::infra::clock::now_ms;
use crate::infra::config::Config;

#[derive(Debug, thiserror::Error)]
pub enum NetworkError {
    #[error("storage: {0}")]
    Storage(#[from] wabot::sqlite::SqliteError),
    #[error("{0}")]
    Refused(String),
}

pub type NetworkResult<T> = Result<T, NetworkError>;

/// How a failure here reaches an HTTP caller.
///
/// A named type rather than a `From<SqliteError>` because both of those
/// are somebody else's types and the orphan rule says so — the same
/// reason `PlatformError` exists. The judgement is the same too: a
/// refusal is the caller's to fix and says what it was, and the node's
/// own storage failure says nothing beyond having happened.
impl From<NetworkError> for wabot::rest::RestError {
    fn from(error: NetworkError) -> Self {
        match error {
            NetworkError::Refused(message) => wabot::rest::RestError::Client {
                status: 400,
                message,
            },
            other => {
                tracing::error!(error = %other, "network operation failed");
                wabot::rest::RestError::Internal("network operation failed".into())
            }
        }
    }
}

/// What a node can be asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Reachable from the internet: it can be an edge.
    Public,
    /// Runs containers, reached across the overlay.
    Private,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }

    /// Unknown reads as private: a node we cannot place must not be
    /// offered as somewhere to send the internet.
    pub fn parse(text: &str) -> Self {
        match text {
            "public" => Self::Public,
            _ => Self::Private,
        }
    }
}

/// What a node said about how full it is.
///
/// Four numbers, and they are **never** part of "something changed". A
/// reading differs on every report by definition, so counting it as
/// movement would have every report rebuild the route table, rewrite every
/// container's `/etc/hosts` and wake the certificate loop — the storm
/// `api::record` was already fixed for once, arriving through a field
/// nobody thought of as a decision. `note_reachability` cannot do that:
/// it returns `()` and never feeds the caller's count.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Usage {
    pub memory_total: u64,
    pub memory_used: u64,
    pub disk_total: u64,
    pub disk_free: u64,
}

/// What a node has left to promise, as it last reported.
///
/// **Beside [`Usage`] and answering a different question.** Used memory
/// is what containers are touching this second; a machine with 200 MB in
/// use may have promised every byte it has to services that happen to be
/// idle. Placing against a reading is placing against how busy something
/// is, which is not what a placement is deciding.
///
/// `allocatable` is computed on the machine it describes — total minus
/// the reserve that operator set — so what travels is the answer rather
/// than the ingredients. A reader recomputing `total - default` would
/// contradict the operator of a machine it does not administer.
///
/// It rides `note_reachability` like `Usage` and is never part of
/// "something changed". A commitment *is* a decision, unlike a reading,
/// but `memory_allocatable` hangs off `memory_total` — and one number
/// flickering is enough to re-earn the storm `record` was fixed for. See
/// migration `0051`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Capacity {
    pub memory_allocatable: u64,
    pub memory_committed: u64,
    pub cpu_allocatable: u32,
    pub cpu_committed: u32,
    /// Copies held here with no ceiling at all.
    ///
    /// **Not folded into the sums**, and it cannot be: a container with
    /// no limit may take the machine, so a guess would make the
    /// arithmetic look complete while being wrong by an unknown amount.
    /// Carried so a reader can say the sum is a floor rather than a
    /// total.
    pub unbounded: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// Where the world dials it, when it offers to be dialled. `None`
    /// for a private node — including one with a perfectly good address
    /// that has turned the capability off, which is a decision and not
    /// a limitation.
    pub endpoint: Option<String>,
    /// Filled when it joins the overlay.
    pub public_key: Option<String>,
    pub overlay_ip: Option<String>,
    pub is_self: bool,
    pub last_seen_at: Option<i64>,
    /// What this node lets **us** ask of it — learned, never decided
    /// here. The decision lives on that machine, in its own
    /// `node_grant`, and it travels on the report it already sends. See
    /// migration `0026`.
    pub allows: Vec<crate::domain::values::capability::Capability>,
    /// How full that machine is, as it last reported: memory used of
    /// total, then disk free of total.
    ///
    /// `None` for a node that has not reported since the columns existed,
    /// and for this node — which reads its own meters live and does not
    /// need a stored copy. A page that says nothing is right about a node
    /// it has not heard from; a zero would read as an empty machine.
    ///
    /// Totals rather than the breakdown on purpose. Which process holds
    /// which megabyte is that machine's internals and its own console
    /// shows them; what another node needs is "is it running out".
    pub usage: Option<Usage>,
    /// When somebody here said this node is being taken out of service.
    ///
    /// **A decision made here about that machine**, like
    /// `wanted_version` and unlike everything around it — so it does not
    /// travel on a report and is not carried by `save`, which rebuilds
    /// rows from other things. See migration `0053`.
    ///
    /// `None` is in service. A duration rather than a flag because a
    /// node that never comes back to collect its instruction is exactly
    /// where "draining since Tuesday" is the whole story.
    pub draining_at: Option<i64>,
    /// What it has left to promise, as it last reported.
    ///
    /// `None` for a node that has not reported since the columns existed
    /// — and for this node, which reads its own meters live. **Different
    /// from a node with nothing left**, and the difference is the whole
    /// point: what cannot be measured is not enforced, but it is not
    /// chosen either. See [`Capacity`].
    pub capacity: Option<Capacity>,
    /// The certificate authority it presented, so a call *to* it over the
    /// overlay can be verified rather than merely encrypted.
    ///
    /// Learned like `allows` and for the same reason: it is a fact about
    /// that machine, held by that machine. `None` is a node that joined
    /// before this existed — dialled the old way, which is not at all. See
    /// migration `0033`.
    pub ca_pem: Option<String>,
    /// The release that machine is running, as it last reported.
    ///
    /// Learned, like the two above. `None` for a node that has not
    /// reported since the column existed — which is also the node that
    /// cannot be asked to update, because it does not know the
    /// instruction.
    pub version: Option<String>,
    /// The release it has been **asked** to be running.
    ///
    /// A decision made here, not a fact about that machine, and the only
    /// column on this row that is. It persists once reached: a node that
    /// was off when somebody asked converges when it comes back, and
    /// "this network is on v0.7.1" stays readable afterwards.
    pub wanted_version: Option<String>,
    /// How that node's last update went, in the words of the machine that
    /// ran it.
    ///
    /// Empty when there is nothing wrong. An update errand is settled
    /// before the binary is touched — it has to be — so this is the only
    /// road a failed install has home. See migration `0048`.
    pub update_note: Option<String>,
}

impl Node {
    /// Whether this node can be asked to serve traffic for a name.
    ///
    /// Both halves are required: an endpoint the world can dial, and a
    /// kind that says so. A row with one and not the other is a node
    /// part-way through being set up, and sending a hostname to it
    /// would publish a name that resolves to nothing.
    ///
    /// For this node's own row the kind already carries its answer to
    /// [`crate::domain::values::capability::Capability::Edge`], and for any other node it
    /// carries what that node reported about itself — so a node that
    /// declines to be an edge stops being offered as one everywhere,
    /// from the one place it decided.
    pub fn may_be_edge(&self) -> bool {
        self.kind == Kind::Public && self.endpoint.is_some()
    }
}

/// The nodes this one may ask for `capability`.
///
/// **Two conditions, and the second is learned rather than decided
/// here.** A node has to be able to do the thing at all, and it has to
/// let this one ask: `allows` is what that machine reported about its
/// own grants, and reading the local `node_grant` table instead answers
/// the opposite question — which is the trap the first version of the
/// edge picker walked into. This node asks itself through the setting,
/// because it needs no grant to instruct itself.
///
/// **Whether an address is required is [`crate::domain::values::capability::Capability::needs_endpoint`]
/// rather than a branch here**, so a capability added later cannot
/// arrive without an answer — which is exactly what that method was
/// written for.
///
/// One function because the answer was asked in six places: the form
/// that chooses edges, the POST that saves them, the DNS check, the
/// placement picker, and the three dispatch loops that skip a node which
/// no longer consents. Six copies of a rule about consent is how one of
/// them ends up out of date, and one of them already had — the placement
/// picker offered nodes for a database copy on `host` while the errand
/// asked for `store`, so the console showed a copy placed that was never
/// sent anywhere.
pub async fn candidates_for(
    database: &SqliteDatabase,
    capability: crate::domain::values::capability::Capability,
) -> NetworkResult<Vec<Node>> {
    // Read once rather than per row: it is one settings row and the
    // answer cannot differ between two nodes in the same list.
    let here = capability::provides(database, capability).await;
    Ok(all(database)
        .await?
        .into_iter()
        .filter(|node| !capability.needs_endpoint() || node.may_be_edge())
        .filter(|node| match node.is_self {
            true => here,
            false => node.allows.contains(&capability),
        })
        .collect())
}

/// The nodes that could answer for a hostname.
pub async fn edge_candidates(database: &SqliteDatabase) -> NetworkResult<Vec<Node>> {
    candidates_for(
        database,
        crate::domain::values::capability::Capability::Edge,
    )
    .await
}

fn read(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Node> {
    Ok(Node {
        id: row.get(0)?,
        name: row.get(1)?,
        kind: Kind::parse(&row.get::<_, String>(2)?),
        endpoint: row.get(3)?,
        public_key: row.get(4)?,
        overlay_ip: row.get(5)?,
        is_self: row.get::<_, i64>(6)? != 0,
        last_seen_at: row.get(7)?,
        allows: crate::domain::values::capability::parse_list(
            &row.get::<_, Option<String>>(8)?.unwrap_or_default(),
        ),
        ca_pem: row.get(9)?,
        // All four or none. A row with some of them is a node that
        // reported before the columns existed and cannot have any, so
        // there is no partial case to represent — and `Some` with a zero
        // in it would render as a machine with no memory.
        usage: match (
            row.get::<_, Option<i64>>(10)?,
            row.get::<_, Option<i64>>(11)?,
            row.get::<_, Option<i64>>(12)?,
            row.get::<_, Option<i64>>(13)?,
        ) {
            (Some(memory_total), Some(memory_used), Some(disk_total), Some(disk_free)) => {
                Some(Usage {
                    memory_total: memory_total as u64,
                    memory_used: memory_used as u64,
                    disk_total: disk_total as u64,
                    disk_free: disk_free as u64,
                })
            }
            _ => None,
        },
        version: row.get(14)?,
        wanted_version: row.get(15)?,
        update_note: row.get(16)?,
        // All five or none, the same rule as the reading above: a node
        // that reported before these existed cannot have some of them,
        // and a `Some` holding zeroes would read as a machine with
        // nothing left to give.
        capacity: match (
            row.get::<_, Option<i64>>(17)?,
            row.get::<_, Option<i64>>(18)?,
            row.get::<_, Option<i64>>(19)?,
            row.get::<_, Option<i64>>(20)?,
            row.get::<_, Option<i64>>(21)?,
        ) {
            (
                Some(memory_allocatable),
                Some(memory_committed),
                Some(cpu_allocatable),
                Some(cpu_committed),
                Some(unbounded),
            ) => Some(Capacity {
                memory_allocatable: memory_allocatable as u64,
                memory_committed: memory_committed as u64,
                cpu_allocatable: cpu_allocatable as u32,
                cpu_committed: cpu_committed as u32,
                unbounded: unbounded as u32,
            }),
            _ => None,
        },
        draining_at: row.get(22)?,
    })
}

const COLUMNS: &str = "\"id\", \"name\", \"kind\", \"endpoint\", \"public_key\", \
                       \"overlay_ip\", \"is_self\", \"last_seen_at\", \"allows\", \
                       \"ca_pem\", \"memory_total\", \"memory_used\", \"disk_total\", \
                       \"disk_free\", \"version\", \"wanted_version\", \"update_note\", \
                       \"memory_allocatable\", \"memory_committed\", \"cpu_allocatable\", \
                       \"cpu_committed\", \"unbounded\", \"draining_at\"";

/// Write, or bring up to date, the row for the node this process is.
///
/// Called by `install` and again by every `serve`, because neither one
/// on its own is enough: an update replaces the binary and restarts
/// without running the installer, and a node installed before this
/// existed has no row at all. Convergent, like every install step — it
/// asks what this node is, not whether it has been asked before.
///
/// The id is minted once and then kept for ever. It is what other nodes
/// call this one, so a new one on every start would be a node that
/// looked like a stranger to everybody it had joined.
/// The name every node has, whatever else it has.
///
/// **Derived from the id, never stored.** No column, nothing on the wire
/// and no two places that can disagree about what a node is called — the
/// id is already minted at install and kept for ever, which is exactly
/// the lifetime this name needs.
///
/// It needs no DNS. A node dialling another resolves this to that node's
/// overlay address itself, which is what makes the whole thing work for a
/// node behind NAT with nothing forwarded: see `call::to_node`, and phase
/// 9 in `docs/network.md` for why the premise that this was impossible was
/// false.
///
/// `.node` is not a public suffix and is not meant to be. A name that
/// could resolve in the world's DNS is a name somebody could be sent to by
/// mistake, and this one is only ever looked up in a map this node wrote.
///
/// **Lower case, because everything that touches a hostname normalises
/// it and they do not all normalise at the same moment.** An id is mixed
/// case; a URI's host is lowercased by the `http` crate, the route table
/// lowercases what it stores, and rustls compares DNS names
/// case-insensitively. Producing the mixed-case form and letting each
/// layer fix it cost two node runs — a resolver that refused the name it
/// was built for, and a route that existed under a spelling the test did
/// not look for. So the name is lower case at birth and nobody downstream
/// has a decision to make.
///
/// Two ids differing only in case would be one name here. That is the
/// collision the id itself would already have to survive, and the join
/// refuses an id this node is using.
pub fn internal_name(id: &str) -> String {
    format!("{}.node", id.to_ascii_lowercase())
}

/// Throw away this node's identity, so the next start mints a new one.
///
/// **Everything that says who this machine is to other machines**: its
/// own row, the authorities it takes orders from, the credentials it
/// presents to them, and the grants it made to them. Restoring a backup
/// onto a *different* node means holding somebody else's data, and
/// keeping any of these would mean two machines answering to one id —
/// which the overlay resolves by the two of them fighting over an
/// address.
///
/// The rows about *other* nodes go too. They describe a relationship
/// this machine no longer has: a node it never joined, holding a key it
/// cannot use.
///
/// The one thing deliberately kept is everything that is not the
/// network — projects, services, volumes, databases. Taking the data
/// and being a new node is the whole point of asking.
pub async fn forget_self(database: &SqliteDatabase) -> NetworkResult<()> {
    database
        .write(move |connection| {
            connection.execute("DELETE FROM node", [])?;
            connection.execute("DELETE FROM authority", [])?;
            connection.execute("DELETE FROM node_grant", [])?;
            connection.execute("DELETE FROM enrolment", [])?;
            // Errands are addressed to node ids that no longer mean
            // anything here, and one addressed to the id this machine
            // has just stopped being would be carried out by whoever
            // takes that id next.
            connection.execute("DELETE FROM errand", [])?;
            Ok(())
        })
        .await?;
    Ok(())
}

/// Is this name an address only this network can reach?
///
/// Only a literal counts: a *name* that resolves to a private address is
/// somebody's split-horizon DNS and their business. What this refuses is
/// the address itself standing in for a name, which is what makes it an
/// endpoint no other node can use.
pub(crate) fn is_private_address(domain: &str) -> bool {
    match domain.trim().parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(address)) => {
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_unspecified()
                // 100.64.0.0/10, which is what a carrier hands out and
                // nothing outside it can reach.
                || (address.octets()[0] == 100 && (64..128).contains(&address.octets()[1]))
        }
        Ok(std::net::IpAddr::V6(address)) => {
            address.is_loopback()
                || address.is_unspecified()
                // fc00::/7 and fe80::/10 — unique-local and link-local.
                || (address.segments()[0] & 0xfe00) == 0xfc00
                || (address.segments()[0] & 0xffc0) == 0xfe80
        }
        Err(_) => false,
    }
}

pub async fn ensure_self(database: &SqliteDatabase, config: &Config) -> NetworkResult<Node> {
    let existing = me(database).await?;
    let domain = crate::infra::node::settings::domain(database).await;

    // Derived, not stored: a node answers to a name or it does not, and
    // an operator who cleared the domain has made this node private
    // whatever it used to be.
    //
    // **Except a name that is a private address**, which is not an
    // endpoint at all. Found on Jorge's own network: before the console
    // answered on this machine's addresses, the way in from another PC on
    // the LAN was to name the node `192.168.1.55` — and that made it
    // *public*, with a `192.168.1.55:443` endpoint its authority then held
    // as somewhere the world could dial. It offered the node as an edge,
    // it sent WireGuard handshakes into its own network, and with a census
    // it would hand that address to every other member as reachable.
    //
    // A public address typed as a domain is a different thing and stays
    // allowed: it really is dialable.
    let endpoint = domain
        .as_ref()
        .filter(|domain| !is_private_address(domain))
        .map(|domain| format!("{domain}:{}", config.edge.https_port));
    // Public means *offering* to answer for names, which takes both an
    // address the world can dial and a node willing to use it. An
    // operator who turned the capability off has made this node private
    // as surely as one who cleared the domain — see `capability`.
    let kind = match endpoint.is_some()
        && capability::provides(
            database,
            crate::domain::values::capability::Capability::Edge,
        )
        .await
    {
        true => Kind::Public,
        false => Kind::Private,
    };
    // And the row says so: a node that will not be an edge must not
    // carry an address that invites one, here or on any node it
    // reports to.
    let endpoint = match kind {
        Kind::Public => endpoint,
        _ => None,
    };

    let node = Node {
        update_note: None,
        // This node's own answer about itself, stored so that every page
        // and every `doctor` reads one column rather than branching on
        // whose row it is looking at. It cannot go stale: an update ends
        // by restarting the process, and this runs at every start.
        version: Some(crate::infra::update::VERSION.to_string()),
        // Carried forward, never re-decided. `save` leaves this column
        // alone, so this is belt as well as braces — and the belt is the
        // one that would have been noticed, because a wanted version
        // cleared at every restart looks like an errand that never went.
        wanted_version: existing
            .as_ref()
            .and_then(|node| node.wanted_version.clone()),
        usage: None,
        draining_at: None,
        capacity: None,
        id: match &existing {
            Some(node) => node.id.clone(),
            None => format!("nd-{}", wabot::prelude::password::generate(12)),
        },
        name: crate::infra::node::name(domain.as_deref()),
        kind,
        endpoint,
        // Carried forward rather than asked for: this reads the key, it
        // does not mint one. A node that never enrols anybody and never
        // joins anything has no use for a key pair, and generating one
        // on every install would be the install deciding otherwise.
        public_key: keys::public_key(database).await,
        overlay_ip: existing.as_ref().and_then(|node| node.overlay_ip.clone()),
        is_self: true,
        // "When this node last heard from it" is not a question about
        // itself, and answering it would put a heartbeat on the page
        // that only ever says now.
        last_seen_at: None,
        // A node needs no permission from itself. What it will do for
        // anybody is `capability::provides`, and the selectors read
        // that for the self row rather than this.
        allows: Vec::new(),
        ca_pem: None,
    };

    save(database, &node).await?;
    Ok(node)
}

/// Everything this node needs before it can enrol anybody.
///
/// A key pair, a row of its own, and an address on the overlay it is
/// about to be the hub of. Done here rather than at install because a
/// node that never enrols anybody and never joins anything needs none
/// of it — and an address allocated at install would be a fact about an
/// overlay that does not exist.
pub async fn ensure_hub(database: &SqliteDatabase, config: &Config) -> NetworkResult<Node> {
    // Before the row, so the public key lands in it rather than on the
    // next start.
    keys::ensure(database).await?;
    let me = ensure_self(database, config).await?;
    if me.overlay_ip.is_some() {
        return Ok(me);
    }

    let me = Node {
        overlay_ip: Some(overlay::allocate(database).await?),
        ..me
    };
    save(database, &me).await?;
    Ok(me)
}

pub async fn all(database: &SqliteDatabase) -> NetworkResult<Vec<Node>> {
    Ok(database
        .read(|connection| {
            // This node first, then by name. Alphabetical alone put the
            // node somebody is looking at second on a list of two, and
            // would bury it on a list of twenty — it is the one row
            // every other row is being compared against.
            let mut statement = connection.prepare(&format!(
                "SELECT {COLUMNS} FROM node ORDER BY \"is_self\" DESC, \"name\""
            ))?;
            let nodes: wabot::sqlite::rusqlite::Result<Vec<Node>> =
                statement.query_map([], read)?.collect();
            nodes
        })
        .await?)
}

pub async fn find(database: &SqliteDatabase, id: &str) -> NetworkResult<Option<Node>> {
    let id = id.to_string();
    Ok(database
        .read(move |connection| {
            connection
                .query_row(
                    &format!("SELECT {COLUMNS} FROM node WHERE \"id\" = ?1"),
                    [id],
                    read,
                )
                .optional()
        })
        .await?)
}

/// The node this process is.
pub async fn me(database: &SqliteDatabase) -> NetworkResult<Option<Node>> {
    Ok(database
        .read(|connection| {
            connection
                .query_row(
                    &format!("SELECT {COLUMNS} FROM node WHERE \"is_self\" = 1"),
                    [],
                    read,
                )
                .optional()
        })
        .await?)
}

/// Learn where another node is, without claiming to know what it is.
///
/// **Narrower than [`save`] on purpose.** `save` writes the whole row,
/// which is right when the answer came from that node about itself — a
/// join, a report — and wrong here: what arrives in an edge errand is a
/// *co-edge's* address and key, and writing a full row would overwrite
/// the kind, the endpoint and the grants of a node this one may already
/// know well. That would turn an authority into a private node with no
/// endpoint, and nothing would say why.
///
/// So this fills in the three things needed to reach a machine and leaves
/// every judgement about it alone.
pub async fn learn_peer(
    database: &SqliteDatabase,
    id: &str,
    name: &str,
    overlay_ip: &str,
    public_key: &str,
    ca_pem: &str,
) -> NetworkResult<()> {
    let (id, name, overlay_ip, public_key, ca_pem) = (
        id.to_string(),
        name.to_string(),
        overlay_ip.to_string(),
        public_key.to_string(),
        ca_pem.to_string(),
    );
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO node \
                   (\"id\", \"name\", \"kind\", \"endpoint\", \"public_key\", \
                    \"overlay_ip\", \"is_self\", \"joined_at\", \"allows\", \"ca_pem\") \
                 VALUES (?1, ?2, 'private', NULL, ?3, ?4, 0, ?5, '', ?6) \
                 ON CONFLICT (\"id\") DO UPDATE SET \
                   \"public_key\" = excluded.\"public_key\", \
                   \"overlay_ip\" = excluded.\"overlay_ip\", \
                   \"ca_pem\" = excluded.\"ca_pem\"",
                (id, name, public_key, overlay_ip, now_ms(), ca_pem),
            )?;
            Ok(())
        })
        .await?;
    Ok(())
}

/// Write a node, or update what is known about one.
///
/// Convergent, like every install step: it asks about the node, not
/// about whether it has been seen before.
pub async fn save(database: &SqliteDatabase, node: &Node) -> NetworkResult<()> {
    let node = node.clone();
    Ok(database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO node \
                   (\"id\", \"name\", \"kind\", \"endpoint\", \"public_key\", \"overlay_ip\", \
                    \"is_self\", \"joined_at\", \"last_seen_at\", \"allows\", \"ca_pem\", \
                    \"memory_total\", \"memory_used\", \"disk_total\", \"disk_free\", \
                    \"version\", \"update_note\", \"memory_allocatable\", \
                    \"memory_committed\", \"cpu_allocatable\", \"cpu_committed\", \
                    \"unbounded\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                         ?16, ?17, ?18, ?19, ?20, ?21, ?22) \
                 ON CONFLICT (\"id\") DO UPDATE SET \
                   \"name\" = excluded.\"name\", \
                   \"kind\" = excluded.\"kind\", \
                   \"endpoint\" = excluded.\"endpoint\", \
                   \"public_key\" = excluded.\"public_key\", \
                   \"overlay_ip\" = excluded.\"overlay_ip\", \
                   \"last_seen_at\" = excluded.\"last_seen_at\", \
                   \"allows\" = excluded.\"allows\", \
                   \"ca_pem\" = excluded.\"ca_pem\", \
                   \"memory_total\" = excluded.\"memory_total\", \
                   \"memory_used\" = excluded.\"memory_used\", \
                   \"disk_total\" = excluded.\"disk_total\", \
                   \"disk_free\" = excluded.\"disk_free\", \
                   \"version\" = excluded.\"version\", \
                   \"update_note\" = excluded.\"update_note\", \
                   \"memory_allocatable\" = excluded.\"memory_allocatable\", \
                   \"memory_committed\" = excluded.\"memory_committed\", \
                   \"cpu_allocatable\" = excluded.\"cpu_allocatable\", \
                   \"cpu_committed\" = excluded.\"cpu_committed\", \
                   \"unbounded\" = excluded.\"unbounded\"",
                // **`wanted_version` is deliberately not here.** Every
                // other column on this row is a fact about that machine,
                // arriving on its report and carried forward by `..node`;
                // that one is a decision made *here* about it, and it has
                // its own statement in `want_version`. Writing it through
                // this upsert would put it at the mercy of every caller
                // that rebuilds a row from something else — and
                // `ensure_self` builds one from the config at every
                // start, which would have cleared it on every restart.
                //
                // `params!` and not a tuple: rusqlite's tuple binding
                // stops at sixteen, and this is seventeen.
                wabot::sqlite::rusqlite::params![
                    node.id,
                    node.name,
                    node.kind.as_str(),
                    node.endpoint,
                    node.public_key,
                    node.overlay_ip,
                    i64::from(node.is_self),
                    now_ms(),
                    node.last_seen_at,
                    crate::domain::values::capability::to_list(&node.allows),
                    node.ca_pem,
                    // Bound as four values rather than a struct, and every
                    // one of them named in the INSERT above. A parameter
                    // nobody uses is not a warning — `adopt` bound
                    // `owner_domain` and left the column out of its
                    // statement, and the fix reached nobody.
                    node.usage.map(|usage| usage.memory_total as i64),
                    node.usage.map(|usage| usage.memory_used as i64),
                    node.usage.map(|usage| usage.disk_total as i64),
                    node.usage.map(|usage| usage.disk_free as i64),
                    node.version,
                    node.update_note,
                    // And the same again for what it has left to promise.
                    // Five values, five columns above — the rule that
                    // `adopt` broke is worth restating where it would
                    // break the same way.
                    node.capacity.map(|room| room.memory_allocatable as i64),
                    node.capacity.map(|room| room.memory_committed as i64),
                    node.capacity.map(|room| i64::from(room.cpu_allocatable)),
                    node.capacity.map(|room| i64::from(room.cpu_committed)),
                    node.capacity.map(|room| i64::from(room.unbounded)),
                ],
            )?;
            Ok(())
        })
        .await?)
}

/// Stop knowing about a node.
///
/// One direction only, and it says so on the page: the other node still
/// holds this one as an authority until somebody revokes it there. That
/// is the model working rather than a gap in it — a grant is the
/// granting node's to withdraw, and nothing here can reach in and do it
/// for them.
pub async fn forget(database: &SqliteDatabase, id: &str) -> NetworkResult<()> {
    let id = id.to_string();
    Ok(database
        .write(move |connection| {
            connection.execute(
                "DELETE FROM node WHERE \"id\" = ?1 AND \"is_self\" = 0",
                [id],
            )?;
            Ok(())
        })
        .await?)
}

// ---------- who may configure this node ---------------------------------

/// A grant, as the nodes page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Authority {
    pub node_id: String,
    pub granted_at: i64,
    pub revoked_at: Option<i64>,
}

impl Authority {
    pub fn live(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// Every node this one has ever taken instructions from.
///
/// Revoked ones included, because "this used to be allowed" is the
/// thing somebody comes to this page to check.
pub async fn authorities(database: &SqliteDatabase) -> NetworkResult<Vec<Authority>> {
    Ok(database
        .read(|connection| {
            connection
                .prepare(
                    "SELECT \"node_id\", \"granted_at\", \"revoked_at\" \
                     FROM authority ORDER BY \"granted_at\" DESC",
                )?
                .query_map([], |row| {
                    Ok(Authority {
                        node_id: row.get(0)?,
                        granted_at: row.get(1)?,
                        revoked_at: row.get(2)?,
                    })
                })?
                .collect()
        })
        .await?)
}

/// Whether `node_id` may send this node errands.
///
/// Nothing asks yet: an errand needs somewhere to arrive, and the
/// endpoint that receives one is phase 3. This is the check it will
/// make, written and tested beside the grant it reads — the two are one
/// decision, and splitting them across phases is how the second half
/// gets written against a half-remembered version of the first.
#[allow(dead_code)]
pub async fn is_authorised(database: &SqliteDatabase, node_id: &str) -> bool {
    let node_id = node_id.to_string();
    let granted: SqliteResult<Option<i64>> = database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT 1 FROM authority WHERE \"node_id\" = ?1 AND \"revoked_at\" IS NULL",
                    [node_id],
                    |row| row.get(0),
                )
                .optional()
        })
        .await;

    match granted {
        Ok(found) => found.is_some(),
        // A grant nobody can read is not a grant. Refusing is the only
        // safe direction: the cost is an errand that has to be sent
        // again, and the alternative is obeying whoever asked.
        Err(error) => {
            tracing::warn!(%error, "could not read the authority table; refusing");
            false
        }
    }
}

/// Take instructions from a node, and keep what it takes to ask.
///
/// Two forms of the same secret, and they are not redundant. The hash
/// is the record of what was granted. The clear copy is this node's
/// **own credential** for calling that authority — errands are
/// collected, not delivered, so this side is the one that has to prove
/// who it is. See migration `0018`.
pub async fn grant(database: &SqliteDatabase, node_id: &str, token: &str) -> NetworkResult<()> {
    let (node_id, hash, secret) = (node_id.to_string(), sha256_hex(token), token.to_string());
    Ok(database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO authority \
                   (\"node_id\", \"token_hash\", \"secret\", \"granted_at\") \
                 VALUES (?1, ?2, ?3, ?4) \
                 ON CONFLICT (\"node_id\") DO UPDATE SET \
                   \"token_hash\" = excluded.\"token_hash\", \
                   \"secret\" = excluded.\"secret\", \
                   \"granted_at\" = excluded.\"granted_at\", \
                   \"revoked_at\" = NULL",
                (node_id, hash, secret, now_ms()),
            )?;
            Ok(())
        })
        .await?)
}

/// What this node presents when it asks `node_id` for work.
///
/// `None` for an authority granted before errands existed — there is
/// nothing to derive it from, and re-joining is what fixes it. Also
/// `None` once revoked, which is the point: a revoked authority is one
/// this node stops asking.
///
/// Nothing reads it yet: the cron that collects errands is what does,
/// and it lands with the meaning of a `host` errand.
#[allow(dead_code)]
pub async fn credential_for(database: &SqliteDatabase, node_id: &str) -> Option<String> {
    let node_id = node_id.to_string();
    let found: NetworkResult<Option<Option<String>>> = database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT \"secret\" FROM authority \
                     WHERE \"node_id\" = ?1 AND \"revoked_at\" IS NULL",
                    [node_id],
                    |row| row.get(0),
                )
                .optional()
        })
        .await
        .map_err(Into::into);

    match found {
        Ok(secret) => secret.flatten(),
        Err(error) => {
            tracing::warn!(%error, "could not read this node's credential for an authority");
            None
        }
    }
}

/// Ask a node to be running a release.
///
/// A **decision**, written on that node's row and kept: a node that was
/// off when somebody asked converges when it comes back, and "this
/// network is on v0.7.1" stays true afterwards rather than being an event
/// that happened once. Its own statement, for the reason `save` gives.
///
/// The instruction that follows from it is queued by
/// [`dispatch_versions`], here and at every boot — never by this alone.
/// The lesson of phase 7, three times over: derived state that nothing
/// recomputes is state that reaches nobody the first time something goes
/// wrong.
pub async fn want_version(
    database: &SqliteDatabase,
    node_id: &str,
    tag: Option<&str>,
) -> NetworkResult<()> {
    let (node_id, tag) = (node_id.to_string(), tag.map(str::to_string));
    Ok(database
        .write(move |connection| {
            connection.execute(
                "UPDATE node SET \"wanted_version\" = ?2 WHERE \"id\" = ?1",
                (node_id, tag),
            )?;
            Ok(())
        })
        .await?)
}

/// Say that a node is being taken out of service, or is back in it.
///
/// **Its own statement**, like `want_version` and for the same reason:
/// every other column on that row is a fact the machine reported and is
/// carried forward by `save`, and this is a decision made here. Written
/// through `save` it would be at the mercy of every caller that rebuilds
/// a row from something else — and `note_reachability` rebuilds one on
/// every report, which would have undrained a node every fifteen
/// seconds.
pub async fn set_draining(
    database: &SqliteDatabase,
    node_id: &str,
    draining: bool,
) -> NetworkResult<()> {
    let (node_id, at) = (node_id.to_string(), draining.then(now_ms));
    Ok(database
        .write(move |connection| {
            connection.execute(
                "UPDATE node SET \"draining_at\" = ?2 WHERE \"id\" = ?1",
                (node_id, at),
            )?;
            Ok(())
        })
        .await?)
}

/// Queue what every node's wanted version implies, and nothing else.
///
/// Convergent on both sides. A node whose reported version already
/// matches is skipped entirely — so this is free on the boots where
/// everything is where it should be, which is almost all of them — and
/// `queue_if_changed` makes a second pass over the same difference cost
/// nothing either.
///
/// **A node that has never reported a version is still asked.** It is
/// either older than the field or has not been heard from, and in both
/// cases the errand is the thing that finds out: an old node refuses it
/// with a sentence about versions, which is an answer somebody can act
/// on, where silence is not.
pub async fn dispatch_versions(database: &SqliteDatabase) -> NetworkResult<usize> {
    let mut queued = 0;
    for node in all(database).await? {
        let Some(wanted) = node.wanted_version.clone() else {
            continue;
        };
        if node
            .version
            .as_deref()
            .is_some_and(|running| crate::infra::update::is_release(&wanted, running))
        {
            continue;
        }
        let payload = serde_json::to_value(errand::Manage {
            version: wanted.clone(),
        })
        .map_err(|error| NetworkError::Refused(error.to_string()))?;
        if errand::queue_if_changed(
            database,
            &node.id,
            errand::Kind::Manage,
            "manage:version",
            &payload,
        )
        .await?
        .is_some()
        {
            tracing::info!(node = %node.id, version = %wanted, "asked a node to be on a release");
            queued += 1;
        }
    }
    Ok(queued)
}

/// Ask a node to do something once.
///
/// Not desired state and not deduplicated: every call is a new errand
/// with a new id, because "restart" asked twice means twice. The id is
/// what stops the *same* asking happening twice — see `collect::do_once`.
pub async fn ask_once(
    database: &SqliteDatabase,
    node_id: &str,
    action: errand::Action,
) -> NetworkResult<()> {
    let payload = serde_json::to_value(errand::Command { action })
        .map_err(|error| NetworkError::Refused(error.to_string()))?;
    errand::queue(database, node_id, errand::Kind::Command, &payload).await?;
    Ok(())
}

// ---------- dialling in ---------------------------------------------------
//
// The direction phase 9 proved possible and left unauthenticated. A node
// answering on its overlay address knows the packets came from a peer and
// nothing above that says *which*, so anything with an answer in it —
// a log, a reading, a list — carries a secret of its own.

/// What `authority_id` must present to be listened to by this node.
///
/// **Derived, never stored.** One key of this node's own, and the asking
/// node's id: so this node keeps no copy of the secret to be read out of
/// its database, can recompute it to hand out again on any report, and
/// withdraws every one of them at once by rotating the key. A column of
/// hashes would do the first and neither of the others.
///
/// It is not an HMAC and does not need to be. The message is not
/// attacker-chosen — it is a node id this node already holds a row for —
/// and the digest is used as a bearer token rather than as a signature
/// over anything, so the extension attack a bare prefix invites has
/// nothing to forge: a longer message is not another node's id.
pub async fn dial_secret_for(
    database: &SqliteDatabase,
    authority_id: &str,
) -> NetworkResult<String> {
    let key = match crate::infra::node::settings::read(database, DIAL_KEY).await? {
        Some(key) => key,
        None => {
            let key = wabot::prelude::password::generate(48);
            crate::infra::node::settings::write(database, DIAL_KEY, &key).await?;
            key
        }
    };
    Ok(crate::infra::accounts::sha256_hex(&format!(
        "{key}:{authority_id}"
    )))
}

const DIAL_KEY: &str = "node.dial.key";

/// Which of this node's authorities presented this, if any.
///
/// Recomputed per authority and compared in constant time. A revoked one
/// is not asked about: revoking is what it is for.
pub async fn who_dialled(
    database: &SqliteDatabase,
    presented: &str,
) -> NetworkResult<Option<String>> {
    for authority in authorities(database).await? {
        if authority.revoked_at.is_some() {
            continue;
        }
        let expected = dial_secret_for(database, &authority.node_id).await?;
        if crate::infra::accounts::constant_time_eq(presented, &expected) {
            return Ok(Some(authority.node_id));
        }
    }
    Ok(None)
}

/// Keep what a node handed this one for dialling it back.
///
/// Outside [`Node`] and with a statement of its own, like the LAN
/// addresses in migration `0046` — and here for a second reason: a row
/// rebuilt from a report or from the config must not be able to take a
/// credential away as a side effect.
pub async fn remember_dial_secret(
    database: &SqliteDatabase,
    node_id: &str,
    secret: &str,
) -> NetworkResult<()> {
    let (node_id, secret) = (node_id.to_string(), secret.to_string());
    Ok(database
        .write(move |connection| {
            connection.execute(
                "UPDATE node SET \"dial_secret\" = ?2 WHERE \"id\" = ?1",
                (node_id, secret),
            )?;
            Ok(())
        })
        .await?)
}

/// What `node_id` has agreed this node may ask of it, as it said in
/// answer to a report.
///
/// A statement of its own rather than a field of a saved row, for the
/// reason the dial secret above has one: a row rebuilt from an older
/// read must not be able to put back what that node has since changed.
/// Whether anything changed, so a node saying the same thing every
/// fifteen seconds is not logged every fifteen seconds.
pub async fn accept_allows(
    database: &SqliteDatabase,
    node_id: &str,
    allows: &[crate::domain::values::capability::Capability],
) -> NetworkResult<bool> {
    let (node_id, allows) = (
        node_id.to_string(),
        crate::domain::values::capability::to_list(allows),
    );
    Ok(database
        .write(move |connection| {
            Ok(connection.execute(
                "UPDATE node SET \"allows\" = ?2 \
                 WHERE \"id\" = ?1 AND \"is_self\" = 0 AND \"allows\" IS NOT ?2",
                (node_id, allows),
            )? > 0)
        })
        .await?)
}

/// The release a node said it runs, in its answer to a report. Whether
/// anything changed, for the same reason [`accept_allows`] says.
pub async fn accept_version(
    database: &SqliteDatabase,
    node_id: &str,
    version: &str,
) -> NetworkResult<bool> {
    let (node_id, version) = (node_id.to_string(), version.to_string());
    Ok(database
        .write(move |connection| {
            Ok(connection.execute(
                "UPDATE node SET \"version\" = ?2 \
                 WHERE \"id\" = ?1 AND \"is_self\" = 0 AND \"version\" IS NOT ?2",
                (node_id, version),
            )? > 0)
        })
        .await?)
}

/// What to present when dialling `node_id`, if it has said.
pub async fn dial_secret_of(database: &SqliteDatabase, node_id: &str) -> Option<String> {
    let node_id = node_id.to_string();
    let found: SqliteResult<Option<Option<String>>> = database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT \"dial_secret\" FROM node WHERE \"id\" = ?1",
                    [node_id],
                    |row| row.get(0),
                )
                .optional()
        })
        .await;
    match found {
        Ok(secret) => secret.flatten(),
        Err(error) => {
            tracing::warn!(%error, "could not read what to present to a node");
            None
        }
    }
}

/// What to present when calling `node_id`, whichever side of the
/// relationship this node is on.
///
/// Two credentials, one question. A node this one takes orders from knows
/// it by the secret its join token carried; a node this one enrolled
/// knows it by the secret that node derived and sent on a report. The
/// door on the other side accepts either — see `api::caller` — so every
/// caller here picks the one it has rather than knowing which shape of
/// relationship it is in.
pub async fn credential_to(database: &SqliteDatabase, node_id: &str) -> Option<String> {
    match credential_for(database, node_id).await {
        Some(secret) => Some(secret),
        None => dial_secret_of(database, node_id).await,
    }
}

/// What a copy of one of this node's services is saying, on the machine
/// running it.
///
/// **Over the overlay, in both directions, with whichever credential this
/// node holds for that one.** A member presents the secret its join token
/// carried; a node that enrolled the other presents the one that node
/// derived and sent on a report. The door accepts either — see
/// `api::caller` — so there is one road here rather than two, and it is
/// the road that reaches a private node behind NAT.
///
/// The reason comes back as the error, whatever it was: a node with no
/// overlay session, a service it does not think is this one's, a copy
/// with no log yet. Every one of those is something to print on the page
/// that asked, and none of them is a failure of this node.
pub async fn replica_log(
    database: &SqliteDatabase,
    holder: &str,
    project: &str,
    service: &str,
    slot: u32,
    all: bool,
) -> Result<api::LogRead, String> {
    let (node, secret) = holder_and_credential(database, holder).await?;
    let follow = errand::follows_logs(node.version.as_deref());
    let body = serde_json::to_string(&api::LogWanted {
        project: project.to_string(),
        service: service.to_string(),
        slot,
        all,
        follow,
    })
    .map_err(|error| error.to_string())?;

    match call::ask_node(&node, "/api/network/replica-log", Some(body), Some(&secret)).await {
        Ok((status, text)) if status.is_success() => match follow {
            true => serde_json::from_str(&text).map_err(|error| error.to_string()),
            false => Ok(api::LogRead { text, next: 0 }),
        },
        // The far side answers a refusal as `{"error": …}`, the shape
        // every other endpoint here uses. Unwrapped so the page shows the
        // sentence rather than the JSON around it.
        Ok((_, text)) => Err(refusal_of(text)),
        Err(error) => Err(error.to_string()),
    }
}

/// What a copy of one of this node's services measured on the machine
/// running it, by the same road and the same credential as its log.
pub async fn replica_history(
    database: &SqliteDatabase,
    holder: &str,
    project: &str,
    service: &str,
    slot: u32,
    window: (i64, i64),
) -> Result<api::History, String> {
    let (node, secret) = holder_and_credential(database, holder).await?;
    if !errand::keeps_history(node.version.as_deref()) {
        return Err(format!("{} does not keep measurements yet", node.name));
    }
    let body = serde_json::to_string(&api::HistoryWanted {
        project: project.to_string(),
        service: service.to_string(),
        slot,
        from: window.0,
        to: window.1,
    })
    .map_err(|error| error.to_string())?;
    match call::ask_node(
        &node,
        "/api/network/replica-history",
        Some(body),
        Some(&secret),
    )
    .await
    {
        Ok((status, text)) if status.is_success() => {
            serde_json::from_str(&text).map_err(|error| error.to_string())
        }
        Ok((_, text)) => Err(refusal_of(text)),
        Err(error) => Err(error.to_string()),
    }
}

/// Bring this node's copy of a far copy's history up to now, from a day
/// before the last ten minutes kept here.
///
/// The day is for the events: a span that closed since is closed here too.
/// Each answer carries both halves, so one call covers the usual case, and
/// a week at a time keeps a first gathering under what one call may carry.
/// It once asked the whole window again for its events, measurements
/// included, which past three weeks is more than that.
///
/// A copy asked within the last minute is not asked again, and its answer
/// then stands: the page is clicked through a day at a time, and a node
/// that does not answer would otherwise cost every click its timeout.
pub async fn gather_history(
    database: &SqliteDatabase,
    holder: &str,
    names: (&str, &str, u32),
    container: &str,
    service_id: &str,
    window: (i64, i64),
) -> Result<(), String> {
    const ASKED_WITHIN: i64 = 60_000;
    type Asked = std::collections::BTreeMap<String, (i64, Result<(), String>)>;
    static ASKED: std::sync::Mutex<Asked> = std::sync::Mutex::new(Asked::new());
    let remembered = ASKED
        .lock()
        .ok()
        .and_then(|asked| asked.get(container).cloned())
        .filter(|(at, _)| window.1 - at < ASKED_WITHIN);
    if let Some((_, answer)) = remembered {
        return answer;
    }
    let answer = gather(database, holder, names, container, service_id, window).await;
    if let Ok(mut asked) = ASKED.lock() {
        asked.retain(|_, (at, _)| window.1 - *at < ASKED_WITHIN);
        asked.insert(container.to_string(), (window.1, answer.clone()));
    }
    answer
}

async fn gather(
    database: &SqliteDatabase,
    holder: &str,
    names: (&str, &str, u32),
    container: &str,
    service_id: &str,
    window: (i64, i64),
) -> Result<(), String> {
    const DAY: i64 = 86_400_000;
    const WEEK: i64 = 7 * DAY;
    let (project, service, slot) = names;
    let kept = crate::infra::repositories::copy_metrics::latest(database, container)
        .await
        .map_err(|error| error.to_string())?;
    let mut from = kept
        .map(|bucket| bucket + crate::domain::entities::copy_metric::BUCKET_MS)
        .unwrap_or(window.0)
        .max(window.0)
        - DAY;
    while from < window.1 {
        let to = (from + WEEK).min(window.1);
        let history = replica_history(database, holder, project, service, slot, (from, to)).await?;
        crate::infra::repositories::copy_metrics::write(database, history.metrics)
            .await
            .map_err(|error| error.to_string())?;
        crate::infra::repositories::service_events::keep(database, service_id, history.events)
            .await
            .map_err(|error| error.to_string())?;
        from = to;
    }
    Ok(())
}

/// Whether the node holding a copy follows its log for this one.
pub async fn follows_logs(database: &SqliteDatabase, holder: &str) -> bool {
    match find(database, holder).await {
        Ok(Some(node)) => errand::follows_logs(node.version.as_deref()),
        _ => false,
    }
}

/// What a copy on another node goes on saying, from `from`, as the events
/// that node writes.
///
/// Handed on as they arrive rather than read and written again: they are
/// the events a page's island reads, written by `deploy::logs::follow` on
/// that node exactly as on this one.
pub async fn follow_replica_log(
    database: &SqliteDatabase,
    holder: &str,
    project: &str,
    service: &str,
    slot: u32,
    from: u64,
) -> Result<impl futures_util::Stream<Item = Result<wabot::rest::axum::body::Bytes, String>>, String>
{
    use futures_util::StreamExt;
    use http_body_util::BodyExt;

    let (node, secret) = holder_and_credential(database, holder).await?;
    let body = serde_json::to_string(&api::LogFollowed {
        project: project.to_string(),
        service: service.to_string(),
        slot,
        from,
    })
    .map_err(|error| error.to_string())?;
    let response = call::listen_to_node(&node, "/api/network/replica-log/live", body, &secret)
        .await
        .map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        let text = response
            .into_body()
            .collect()
            .await
            .map(|body| String::from_utf8_lossy(&body.to_bytes()).into_owned())
            .unwrap_or_default();
        return Err(refusal_of(text));
    }
    Ok(response.into_body().into_data_stream().map(|frame| {
        frame.map_err(|error| format!("the connection to the node running it broke: {error}"))
    }))
}

async fn holder_and_credential(
    database: &SqliteDatabase,
    holder: &str,
) -> Result<(Node, String), String> {
    let node = find(database, holder)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "this node has no row for the one holding that copy".to_string())?;
    let secret = crate::infra::network::credential_to(database, holder)
        .await
        .ok_or_else(|| {
            "that node has not said how to authenticate to it — it has not reported \
             since this version"
                .to_string()
        })?;
    Ok((node, secret))
}

fn refusal_of(text: String) -> String {
    serde_json::from_str::<api::Refusal>(&text)
        .map(|refusal| refusal.error)
        .unwrap_or(text)
}

/// Stop taking errands from a node, without forgetting that it once
/// could. Joining must not be a one-way door.
pub async fn revoke(database: &SqliteDatabase, node_id: &str) -> NetworkResult<()> {
    let node_id = node_id.to_string();
    Ok(database
        .write(move |connection| {
            connection.execute(
                "UPDATE authority SET \"revoked_at\" = ?2 WHERE \"node_id\" = ?1",
                (node_id, now_ms()),
            )?;
            Ok(())
        })
        .await?)
}

// ---------- who claimed a name -------------------------------------------
//
// Written in phase 0 and used here: an authority tells an edge to serve
// a name, and this is what refuses the second claim on it. The rule is
// the reason there is no consensus in this design, and it was worth
// settling before anything depended on it.

/// Why a claim was not accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// Somebody else already serves this name here.
    Claimed { by: Option<String> },
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Claimed { by: Some(node) } => {
                write!(f, "already claimed by {node}")
            }
            Self::Claimed { by: None } => write!(f, "already claimed by this node"),
        }
    }
}

/// Claim a name for `authority`, or say who has it.
///
/// A second claim is refused rather than merged or overwritten. Two
/// authorities pointing one hostname at different backends is not a
/// conflict a machine can resolve, and picking one silently would make
/// the wrong answer look like the right one.
///
/// Re-claiming a name you already hold succeeds: the instruction is
/// convergent, and an errand sent twice must not fail the second time.
pub async fn claim(
    database: &SqliteDatabase,
    name: &str,
    authority: Option<&str>,
) -> NetworkResult<Result<(), Refused>> {
    let held = holder(database, name).await?;
    if let Some(existing) = held {
        if existing.as_deref() != authority {
            return Ok(Err(Refused::Claimed { by: existing }));
        }
        return Ok(Ok(()));
    }

    let (name, authority) = (name.to_string(), authority.map(str::to_string));
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO claim (\"name\", \"authority_id\", \"claimed_at\") \
                 VALUES (?1, ?2, ?3)",
                (name, authority, now_ms()),
            )?;
            Ok(())
        })
        .await?;
    Ok(Ok(()))
}

/// `Some(None)` means this node claimed it itself; `None` means nobody
/// has.
async fn holder(database: &SqliteDatabase, name: &str) -> NetworkResult<Option<Option<String>>> {
    let name = name.to_string();
    Ok(database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT \"authority_id\" FROM claim WHERE \"name\" = ?1",
                    [name],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
        })
        .await?)
}

/// Every name this node holds **on another node's behalf**.
///
/// The certificate loop needs it: a name that arrived on an edge errand
/// has no local port row, so reading the `port` table alone would leave
/// the one thing this node was asked to do — answer HTTPS for somebody
/// else's service — served by the local authority's self-signed
/// certificate for ever.
///
/// Names claimed by this node itself are left out. Those already come
/// from the `port` table, and counting them twice would only make the
/// loop ask for the same certificate under two names for one thing.
pub async fn claimed_for_others(database: &SqliteDatabase) -> NetworkResult<Vec<String>> {
    Ok(database
        .read(|connection| {
            connection
                .prepare(
                    "SELECT \"name\" FROM claim \
                     WHERE \"authority_id\" IS NOT NULL ORDER BY \"name\"",
                )?
                .query_map([], |row| row.get(0))?
                .collect()
        })
        .await?)
}

pub async fn claimed_by(database: &SqliteDatabase, name: &str) -> NetworkResult<Option<String>> {
    Ok(holder(database, name).await?.flatten())
}

/// Keep what its owner said about a name this node holds for it.
pub async fn keep_said(database: &SqliteDatabase, name: &str, said: &str) -> NetworkResult<()> {
    let (name, said) = (name.to_string(), said.to_string());
    Ok(database
        .write(move |connection| {
            connection.execute(
                "UPDATE claim SET \"said\" = ?2 WHERE \"name\" = ?1",
                (name, said),
            )?;
            Ok(())
        })
        .await?)
}

/// Every name held for another node with what that node said about it.
pub async fn said_kept(database: &SqliteDatabase) -> NetworkResult<Vec<(String, String)>> {
    Ok(database
        .read(|connection| {
            connection
                .prepare(
                    "SELECT \"name\", \"said\" FROM claim \
                     WHERE \"authority_id\" IS NOT NULL AND \"said\" IS NOT NULL \
                     ORDER BY \"name\"",
                )?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .await?)
}

pub async fn release(database: &SqliteDatabase, name: &str) -> NetworkResult<()> {
    let name = name.to_string();
    Ok(database
        .write(move |connection| {
            connection.execute("DELETE FROM claim WHERE \"name\" = ?1", [name])?;
            Ok(())
        })
        .await?)
}

/// Let go of every name held for an authority this node no longer
/// serves, and forget its route.
///
/// Revoking `edge` withdraws the consent, and until this existed it left
/// behind everything that consent had produced: the claim, the proxy
/// route, and — the one that costs — a certificate order repeating twice
/// a day for a name this node will never answer for, against an
/// authority that locks the account after five failed authorizations.
///
/// The withdrawing errand is the tidy path and it is not enough on its
/// own. It arrives only if the other node is still there, still knows,
/// and still reaches this one; a node revoking a grant is quite often
/// doing it *because* one of those stopped being true. So this is
/// convergent and asks only about now: a claim whose authority does not
/// grant `edge` today is a claim to release, however it was made.
///
/// Returns what it let go of, because a node quietly dropping a name it
/// was answering for is the kind of thing somebody should be able to
/// read in the log.
/// Write down what this node agreed to when it enrolled somebody.
///
/// **The agreement and its record had drifted apart.** A join token says
/// what the minting node *offers*; the joining node writes that down as
/// `allows` and its console offers the authority as a place to send a
/// name — and nothing ever wrote the matching grant here, which is the
/// table `carry_out` reads. So an authority that offered `edge` refused
/// the first edge errand it was handed, with "this node has not agreed to
/// `edge` for that node", about an agreement made days earlier. Found on
/// the real network: the errand travelled the whole way and died on the
/// last line.
///
/// The join path records it now; this is for the nodes that joined before
/// it did, and it asks about the thing rather than about the history —
/// the enrolment row *is* the agreement.
///
/// **Only ever adds.** A grant is read through what this node provides
/// now, so a capability switched off already withdraws everything granted
/// of it; and if a per-node withdrawal is ever added, it has to be able to
/// win against this — a row of its own, not the absence of a grant, or
/// this pass would undo it at the next boot.
pub async fn honour_offers(database: &SqliteDatabase) -> NetworkResult<usize> {
    let mut written = 0;
    for enrolment in enrolment::all(database).await? {
        let (Some(node_id), offers) = (enrolment.used_by, enrolment.offers) else {
            continue;
        };
        if offers.is_empty() {
            continue;
        }
        let mut granted = capability::granted_to(database, &node_id).await;
        // What the operator has since refused this node in particular.
        // Skipped rather than filtered afterwards, so this pass writes no
        // row it would only have to ignore — `granted_to` filters too,
        // which is what makes the withdrawal hold against any path that
        // grants blindly.
        let withdrawn = capability::withdrawn_from(database, &node_id).await;
        let missing: Vec<crate::domain::values::capability::Capability> = offers
            .into_iter()
            .filter(|offered| !granted.contains(offered) && !withdrawn.contains(offered))
            .collect();
        if missing.is_empty() {
            continue;
        }
        granted.extend(missing);
        capability::grant(database, &node_id, &granted).await?;
        tracing::info!(
            node = %node_id,
            granted = granted.iter().map(|one| one.name()).collect::<Vec<_>>().join(", "),
            "recorded what this node offered when it enrolled that one"
        );
        written += 1;
    }
    Ok(written)
}

pub async fn release_ungranted(database: &SqliteDatabase) -> NetworkResult<Vec<String>> {
    let held: Vec<(String, String)> = database
        .read(|connection| {
            connection
                .prepare(
                    "SELECT \"name\", \"authority_id\" FROM claim \
                     WHERE \"authority_id\" IS NOT NULL ORDER BY \"name\"",
                )?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .await?;

    let mut released = Vec::new();
    for (name, authority) in held {
        // `granted_to` reads the grant through what this node provides
        // now, so a switch turned off releases what was granted of it
        // without anybody revoking anything.
        if capability::granted_to(database, &authority)
            .await
            .contains(&crate::domain::values::capability::Capability::Edge)
        {
            continue;
        }
        crate::infra::edge::routes::forget_for_other(database, &name).await?;
        release(database, &name).await?;
        tracing::info!(
            %name,
            %authority,
            "let go of a name: this node no longer serves that node"
        );
        released.push(name);
    }
    Ok(released)
}

fn sha256_hex(value: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

#[cfg(test)]
pub(crate) mod tests {

    /// What a node offered when it enrolled somebody is what it agreed to.
    ///
    /// **The bug this closes travelled the whole way and died on the last
    /// line.** A token said `offers: edge`; the joining node recorded
    /// `allows: edge` and its console duly sent an edge errand; and the
    /// authority refused it with "this node has not agreed to `edge` for
    /// that node" — because nothing had ever written the grant on the side
    /// that enforces it. Found on the real network, as an errand with a
    /// reason, days after the agreement it was refusing.
    #[tokio::test]
    async fn what_a_node_offered_is_what_it_agreed_to() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let admin = admin(&database).await;
        let (enrolment, _) = enrolment::create(
            &database,
            "somebody",
            "10.42.0.7",
            &admin,
            &[crate::domain::values::capability::Capability::Host],
            &[crate::domain::values::capability::Capability::Edge],
        )
        .await
        .expect("minted");

        // Unspent: nothing to record, because nobody has agreed with
        // anybody yet.
        assert_eq!(honour_offers(&database).await.expect("pass"), 0);

        enrolment::spend(&database, &enrolment.id, "nd-joined001")
            .await
            .expect("spent");
        assert_eq!(honour_offers(&database).await.expect("pass"), 1);
        assert_eq!(
            capability::granted_to(&database, "nd-joined001").await,
            vec![crate::domain::values::capability::Capability::Edge]
        );

        // Convergent: the same pass again writes nothing, and it never
        // takes a grant away — a capability switched off is what withdraws
        // one, and that is read at the point of use.
        assert_eq!(honour_offers(&database).await.expect("again"), 0);
    }

    /// A name that is a private address is not an endpoint.
    ///
    /// **Found on Jorge's own network.** Before the console answered on
    /// this machine's addresses, the way in from another PC on the LAN was
    /// to name the node `192.168.1.55` — which made it *public*, with an
    /// endpoint its authority held as somewhere the world could dial. It
    /// offered the node as an edge for hostnames, it sent WireGuard
    /// handshakes into its own network, and a census would have handed
    /// that address to every other member as reachable.
    #[tokio::test]
    async fn a_private_address_is_not_an_endpoint() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = crate::infra::config::Config::default();

        for name in [
            "192.168.1.55",
            "10.0.0.4",
            "172.16.9.9",
            "100.100.1.1",
            "127.0.0.1",
        ] {
            crate::infra::node::settings::set_domain(&database, Some(name))
                .await
                .expect("domain");
            let me = ensure_self(&database, &config).await.expect("self");
            assert_eq!(me.endpoint, None, "{name} became an endpoint");
            assert_eq!(me.kind, Kind::Private, "{name} made this node public");
        }

        // A public address really is dialable, and a name is a name.
        for name in ["203.0.113.9", "node.example"] {
            crate::infra::node::settings::set_domain(&database, Some(name))
                .await
                .expect("domain");
            capability::set_provides(
                &database,
                crate::domain::values::capability::Capability::Edge,
                true,
            )
            .await
            .expect("edge");
            let me = ensure_self(&database, &config).await.expect("self");
            assert_eq!(
                me.endpoint.as_deref(),
                Some(&*format!("{name}:443")),
                "{name} should be reachable"
            );
        }
    }
    use super::*;

    async fn database() -> SqliteDatabase {
        crate::infra::db::open_in_memory().await.expect("open")
    }

    /// An administrator, because an enrolment is minted by somebody and
    /// the column that says who is a foreign key.
    pub(crate) async fn admin(database: &SqliteDatabase) -> String {
        let token = crate::infra::accounts::issue_setup_token(database)
            .await
            .expect("token");
        crate::infra::accounts::create_admin(database, &token, "admin", None)
            .await
            .expect("admin")
            .id
    }

    fn node(id: &str, kind: Kind, endpoint: Option<&str>) -> Node {
        Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: id.into(),
            name: id.into(),
            kind,
            endpoint: endpoint.map(str::to_string),
            public_key: None,
            overlay_ip: None,
            is_self: false,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: None,
        }
    }

    /// One capability is not another, and the picker has to ask about the
    /// one the errand will carry.
    ///
    /// **This is the fault the six copies hid.** The placement form asked
    /// for `host` while a managed database's copy travels as
    /// `Kind::Database` and is consented to as `store`, so a node with one
    /// and not the other was offered, chosen, written as a replica row —
    /// and then skipped in silence at dispatch. The console said the copy
    /// was placed and nothing was ever sent anywhere.
    #[tokio::test]
    async fn a_node_is_only_a_candidate_for_what_it_agreed_to() {
        let database = database().await;

        let mut runs = node("nd-runs", Kind::Private, None);
        runs.allows = vec![crate::domain::values::capability::Capability::Host];
        save(&database, &runs).await.expect("row");

        let mut keeps = node("nd-keeps", Kind::Private, None);
        keeps.allows = vec![crate::domain::values::capability::Capability::Store];
        save(&database, &keeps).await.expect("row");

        let ids =
            |nodes: Vec<Node>| -> Vec<String> { nodes.into_iter().map(|node| node.id).collect() };

        assert_eq!(
            ids(candidates_for(
                &database,
                crate::domain::values::capability::Capability::Host
            )
            .await
            .expect("host")),
            vec!["nd-runs".to_string()],
        );
        assert_eq!(
            ids(candidates_for(
                &database,
                crate::domain::values::capability::Capability::Store
            )
            .await
            .expect("store")),
            vec!["nd-keeps".to_string()],
            "a node that runs containers has not agreed to keep data",
        );
        assert!(
            candidates_for(
                &database,
                crate::domain::values::capability::Capability::Manage
            )
            .await
            .expect("manage")
            .is_empty(),
            "and neither agreed to this one at all",
        );
    }

    /// Whether an address is required comes from the capability, not from
    /// a branch at each call site.
    ///
    /// A private node is a perfectly good place to run a container and can
    /// never answer for a name, so `edge` is the one that also needs
    /// `may_be_edge`. Asking `needs_endpoint` rather than spelling it out
    /// is what stops a capability added later from arriving without an
    /// answer.
    #[tokio::test]
    async fn only_a_capability_that_needs_an_address_asks_for_one() {
        let database = database().await;

        let mut private = node("nd-private", Kind::Private, None);
        private.allows = crate::domain::values::capability::Capability::ALL.to_vec();
        save(&database, &private).await.expect("row");

        assert!(
            candidates_for(
                &database,
                crate::domain::values::capability::Capability::Edge
            )
            .await
            .expect("edge")
            .is_empty(),
            "nothing the world can dial",
        );
        for capability in crate::domain::values::capability::Capability::ALL
            .into_iter()
            .filter(|capability| !capability.needs_endpoint())
        {
            assert_eq!(
                candidates_for(&database, capability)
                    .await
                    .expect("candidates")
                    .len(),
                1,
                "{} does not need an address",
                capability.name()
            );
        }
    }

    /// This node asks itself through the setting, never through `allows`.
    ///
    /// `allows` is what *another* machine reported about its own grants,
    /// and this node's row has none — so a picker reading it would leave
    /// the node that is running the console out of its own list. The
    /// opposite mistake is reading the local `node_grant` table, which
    /// answers who may ask *us*.
    #[tokio::test]
    async fn this_node_is_a_candidate_by_its_own_switch() {
        let database = database().await;

        let mut me = node("nd-self", Kind::Private, None);
        me.is_self = true;
        save(&database, &me).await.expect("row");
        assert!(
            me.allows.is_empty(),
            "and its own row says nothing about what it allows"
        );

        assert_eq!(
            candidates_for(
                &database,
                crate::domain::values::capability::Capability::Host
            )
            .await
            .expect("host")
            .len(),
            1,
            "unset means yes, so this node hosts for itself",
        );

        capability::set_provides(
            &database,
            crate::domain::values::capability::Capability::Host,
            false,
        )
        .await
        .expect("switched off");
        assert!(
            candidates_for(
                &database,
                crate::domain::values::capability::Capability::Host
            )
            .await
            .expect("host")
            .is_empty(),
            "and turning the switch off takes it out of its own list",
        );
    }

    /// The instruction is convergent, so the pass is free when there is
    /// nothing to say.
    ///
    /// Which is what makes it safe to run at every boot beside the other
    /// reconciliations: a node already on the release it was asked for is
    /// asked nothing, for ever, and one that is behind is asked once.
    #[tokio::test]
    async fn a_node_already_at_the_wanted_version_needs_no_errand() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        save(&database, &node("nd-there", Kind::Private, None))
            .await
            .expect("row");

        want_version(&database, "nd-there", Some("v9.9.9"))
            .await
            .expect("asked");
        assert_eq!(
            dispatch_versions(&database).await.expect("pass"),
            1,
            "a node that is not there is asked"
        );
        assert_eq!(
            dispatch_versions(&database).await.expect("again"),
            0,
            "and asked once: the same instruction is not repeated"
        );

        // It reports that it got there — the tag with its `v`, against a
        // version without one, which is the only difference the two
        // spellings ever have.
        let mut arrived = node("nd-other", Kind::Private, None);
        arrived.id = "nd-arrived".into();
        arrived.version = Some("9.9.9".into());
        arrived.wanted_version = Some("v9.9.9".into());
        save(&database, &arrived).await.expect("row");
        want_version(&database, &arrived.id, Some("v9.9.9"))
            .await
            .expect("asked");

        let queued = errand::waiting_here(&database, "nd-arrived").await;
        assert!(
            queued.map(|waiting| waiting.is_empty()).unwrap_or(true),
            "a node already there is asked nothing at all"
        );
    }

    /// A wanted version is a decision made here, and `ensure_self`
    /// rebuilds this node's row from the config at every start.
    ///
    /// It was cleared on every restart in the first version of this,
    /// which reads exactly like an instruction that never went.
    #[tokio::test]
    async fn restarting_does_not_forget_what_this_node_was_asked_for() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = crate::infra::config::Config::default();
        let me = ensure_self(&database, &config).await.expect("self");

        want_version(&database, &me.id, Some("v9.9.9"))
            .await
            .expect("asked");
        let again = ensure_self(&database, &config).await.expect("restart");

        assert_eq!(again.wanted_version.as_deref(), Some("v9.9.9"));
        assert_eq!(
            again.version.as_deref(),
            Some(crate::infra::update::VERSION),
            "and it says what it is running, so no page has to branch on whose row it is"
        );
    }

    /// Being an edge is about being reachable, not about a setting. A
    /// node called public with nowhere to dial is one that has not
    /// finished joining, and sending it a hostname would publish a name
    /// that resolves to nothing.
    #[test]
    fn an_edge_needs_somewhere_to_be_dialled() {
        assert!(node("a", Kind::Public, Some("a.example.com:443")).may_be_edge());
        assert!(!node("b", Kind::Public, None).may_be_edge());
        assert!(!node("c", Kind::Private, Some("10.0.0.2:443")).may_be_edge());
    }

    /// Unknown reads as private: a node we cannot place must never be
    /// offered as somewhere to send the internet.
    #[test]
    fn a_kind_nobody_recognises_is_private() {
        assert_eq!(Kind::parse("public"), Kind::Public);
        assert_eq!(Kind::parse("private"), Kind::Private);
        assert_eq!(Kind::parse("edge"), Kind::Private);
        assert_eq!(Kind::parse(""), Kind::Private);
    }

    #[tokio::test]
    async fn a_node_is_saved_and_found() {
        let database = database().await;
        save(
            &database,
            &node("pub-1", Kind::Public, Some("a.example.com:443")),
        )
        .await
        .expect("save");

        let found = find(&database, "pub-1")
            .await
            .expect("query")
            .expect("there");
        assert_eq!(found.kind, Kind::Public);
        assert!(found.may_be_edge());
        assert_eq!(all(&database).await.expect("query").len(), 1);
    }

    /// The row is what makes the model real rather than described, and
    /// re-running an install must not mint a second identity: the id is
    /// what every other node calls this one.
    #[tokio::test]
    async fn this_node_gets_one_row_and_keeps_its_id() {
        let database = database().await;
        let config = Config::default();

        let first = ensure_self(&database, &config).await.expect("seeded");
        let again = ensure_self(&database, &config).await.expect("converged");

        assert_eq!(first.id, again.id);
        assert!(first.is_self);
        assert_eq!(all(&database).await.expect("query").len(), 1);
        assert_eq!(me(&database).await.expect("query").as_ref(), Some(&again));
    }

    /// The node somebody is looking at is the one every other row is
    /// being compared against. Alphabetical alone put it second on a
    /// list of two, which is where this was noticed.
    #[tokio::test]
    async fn the_node_you_are_on_comes_first() {
        let database = database().await;
        crate::infra::node::settings::set_domain(&database, Some("wabot-deploy-testing.example"))
            .await
            .expect("set");
        ensure_self(&database, &Config::default())
            .await
            .expect("seeded");
        // Sorts before it by name, which is the case that caught this.
        save(&database, &node("nd-joined", Kind::Private, None))
            .await
            .expect("save");

        let listed = all(&database).await.expect("query");
        assert!(listed[0].is_self, "{listed:?}");
    }

    /// Reachability, not a setting: a node with a name the world can
    /// dial is public, and clearing that name makes it private again
    /// whatever it used to be.
    #[tokio::test]
    async fn what_this_node_is_follows_the_name_it_answers_to() {
        let database = database().await;
        let config = Config::default();

        let nameless = ensure_self(&database, &config).await.expect("seeded");
        assert_eq!(nameless.kind, Kind::Private);
        assert!(!nameless.may_be_edge());

        crate::infra::node::settings::set_domain(&database, Some("node.example"))
            .await
            .expect("set");
        let named = ensure_self(&database, &config).await.expect("converged");
        assert!(named.may_be_edge());
        assert_eq!(
            named.endpoint.as_deref(),
            Some(&*format!("node.example:{}", config.edge.https_port))
        );
        // **And the name**, which is the half somebody sees. A node
        // serving `node-1.tobaw.shop` with a real certificate was titled
        // `localhost` — the machine's own hostname, taken at install
        // because there was no domain then, and never recomputed when
        // one arrived. Reported by Jorge.
        assert_eq!(named.name, "node.example");

        crate::infra::node::settings::set_domain(&database, None)
            .await
            .expect("clear");
        assert_eq!(
            ensure_self(&database, &config)
                .await
                .expect("converged")
                .kind,
            Kind::Private
        );
    }

    /// Whatever a node learned about the overlay survives the next
    /// start. Seeding used to be the whole row, which would hand a
    /// joined node's address back to the allocator on every restart.
    #[tokio::test]
    async fn seeding_does_not_forget_the_overlay() {
        let database = database().await;
        let config = Config::default();

        let seeded = ensure_self(&database, &config).await.expect("seeded");
        let mut joined = seeded.clone();
        joined.overlay_ip = Some("10.42.0.7".into());
        save(&database, &joined).await.expect("save");
        keys::ensure(&database).await.expect("keys");

        let restarted = ensure_self(&database, &config).await.expect("converged");
        assert_eq!(restarted.overlay_ip.as_deref(), Some("10.42.0.7"));
        assert_eq!(
            restarted.public_key,
            keys::public_key(&database).await,
            "and it picks up the key once there is one"
        );
    }

    /// Forgetting is one direction, and it must not be a way to remove
    /// the row that says which node this is.
    #[tokio::test]
    async fn a_node_can_be_forgotten_and_this_one_cannot() {
        let database = database().await;
        let config = Config::default();
        let me = ensure_self(&database, &config).await.expect("seeded");
        save(&database, &node("pub-1", Kind::Public, Some("a:443")))
            .await
            .expect("save");

        forget(&database, "pub-1").await.expect("forget");
        assert_eq!(find(&database, "pub-1").await.expect("query"), None);

        forget(&database, &me.id).await.expect("refused quietly");
        assert!(
            find(&database, &me.id).await.expect("query").is_some(),
            "this node deleted itself"
        );
    }

    /// Taking somebody else's data without taking their name.
    ///
    /// **Two machines answering to one node id** is what the alternative
    /// produces, and the overlay settles that by having them fight over
    /// an address. So everything that says who this machine is to other
    /// machines goes: its own row, the authorities it obeys, what it
    /// presents to them, and what it granted them.
    ///
    /// And everything that is *not* the network stays, because taking
    /// the data is the whole reason somebody asked for this.
    #[tokio::test]
    async fn a_new_node_keeps_the_data_and_none_of_the_identity() {
        let database = database().await;
        ensure_self(&database, &Config::default())
            .await
            .expect("self");
        grant(&database, "nd-authority", "a-secret")
            .await
            .expect("grant");
        save(
            &database,
            &Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-other".into(),
                name: "other.example".into(),
                kind: Kind::Public,
                endpoint: Some("other.example:443".into()),
                public_key: None,
                overlay_ip: Some("10.42.0.9".into()),
                is_self: false,
                last_seen_at: None,
                allows: Vec::new(),
                ca_pem: None,
            },
        )
        .await
        .expect("saved");

        // Something that is not the network, which must survive.
        let project = crate::infra::repositories::projects::create(&database, "keep-me")
            .await
            .expect("project");

        assert!(me(&database).await.expect("query").is_some());
        forget_self(&database).await.expect("forgotten");

        assert!(me(&database).await.expect("query").is_none(), "its own row");
        assert!(
            all(&database).await.expect("query").is_empty(),
            "and every row about another node, which describe a relationship this machine no longer has"
        );
        assert!(
            authorities(&database).await.expect("query").is_empty(),
            "and the authorities it took orders from"
        );

        // The data, untouched — the reason somebody asked.
        assert!(
            crate::infra::repositories::projects::find(&database, &project.id)
                .await
                .expect("query")
                .is_some(),
            "the data is what a new node was taking"
        );

        // And the next start mints a fresh identity rather than the old
        // one, which is what makes it a different node.
        let fresh = ensure_self(&database, &Config::default())
            .await
            .expect("a new id");
        assert!(!fresh.id.is_empty());
    }

    /// "This used to be allowed" is what somebody comes to the page to
    /// check, so a revoked grant stays listed rather than vanishing.
    #[tokio::test]
    async fn the_list_of_authorities_keeps_the_revoked_ones() {
        let database = database().await;
        grant(&database, "pub-1", "a-secret").await.expect("grant");
        grant(&database, "pub-2", "another").await.expect("grant");
        revoke(&database, "pub-2").await.expect("revoke");

        let authorities = authorities(&database).await.expect("query");
        assert_eq!(authorities.len(), 2);
        assert_eq!(authorities.iter().filter(|a| a.live()).count(), 1);
    }

    /// Nothing may configure this node until it says so. That is the
    /// whole model: an errand from a stranger is not a conflict to
    /// resolve, it is a request with no standing.
    #[tokio::test]
    async fn a_stranger_may_configure_nothing() {
        let database = database().await;
        assert!(!is_authorised(&database, "pub-1").await);

        grant(&database, "pub-1", "a-secret").await.expect("grant");
        assert!(is_authorised(&database, "pub-1").await);
        assert!(
            !is_authorised(&database, "pub-2").await,
            "and only the one that was granted"
        );
    }

    /// Revoking leaves the row, so "this used to be allowed" stays
    /// readable — and joining is not a one-way door.
    #[tokio::test]
    async fn a_grant_can_be_taken_back_and_given_again() {
        let database = database().await;
        grant(&database, "pub-1", "a-secret").await.expect("grant");

        revoke(&database, "pub-1").await.expect("revoke");
        assert!(!is_authorised(&database, "pub-1").await);

        grant(&database, "pub-1", "another").await.expect("regrant");
        assert!(is_authorised(&database, "pub-1").await, "and again");
    }

    /// The rule that keeps this out of consensus: one authority per
    /// name, and the second is refused rather than merged. Choosing
    /// silently would make the wrong backend look like the right one.
    #[tokio::test]
    async fn a_name_belongs_to_one_authority() {
        let database = database().await;

        assert!(claim(&database, "api.example.com", Some("pub-1"))
            .await
            .expect("claim")
            .is_ok());

        let refused = claim(&database, "api.example.com", Some("pub-2"))
            .await
            .expect("claim")
            .expect_err("refused");
        assert_eq!(
            refused,
            Refused::Claimed {
                by: Some("pub-1".into())
            }
        );
        assert!(
            refused.to_string().contains("pub-1"),
            "and it names who has it: {refused}"
        );
    }

    /// An errand sent twice must not fail the second time — the whole
    /// install story here is convergent, and a retry is not a conflict.
    #[tokio::test]
    async fn claiming_a_name_you_already_hold_is_fine() {
        let database = database().await;
        for _ in 0..3 {
            assert!(claim(&database, "api.example.com", Some("pub-1"))
                .await
                .expect("claim")
                .is_ok());
        }

        release(&database, "api.example.com")
            .await
            .expect("release");
        assert!(
            claim(&database, "api.example.com", Some("pub-2"))
                .await
                .expect("claim")
                .is_ok(),
            "and releasing lets somebody else have it"
        );
    }

    /// The withdrawing errand is the tidy path and it cannot be the only
    /// one: it arrives only if the other node is still there, still
    /// knows and still reaches this one — and a node revoking a grant
    /// is often doing it because one of those stopped being true.
    ///
    /// So this asks about now. A name held for a node this one no
    /// longer serves is let go of at the next boot, and the certificate
    /// loop stops ordering for it.
    #[tokio::test]
    async fn a_name_held_for_a_node_this_one_no_longer_serves_is_let_go_of() {
        let database = database().await;

        capability::grant(
            &database,
            "pub-1",
            &[crate::domain::values::capability::Capability::Edge],
        )
        .await
        .expect("grant");
        capability::grant(
            &database,
            "pub-2",
            &[crate::domain::values::capability::Capability::Edge],
        )
        .await
        .expect("grant");
        for (name, authority) in [("gone.example", "pub-1"), ("kept.example", "pub-2")] {
            claim(&database, name, Some(authority))
                .await
                .expect("claim")
                .expect("free");
            crate::infra::edge::routes::upsert(
                &database,
                name,
                &crate::infra::edge::routes::Upstream::Proxy(vec!["10.42.0.1:30001"
                    .parse()
                    .expect("ok")]),
                None,
            )
            .await
            .expect("route");
        }

        capability::grant(&database, "pub-1", &[])
            .await
            .expect("revoke");
        let released = release_ungranted(&database).await.expect("released");

        assert_eq!(released, vec!["gone.example".to_string()]);
        assert_eq!(
            claimed_for_others(&database).await.expect("claims"),
            vec!["kept.example".to_string()],
            "a name held for a node this one still serves was taken too"
        );
        let routes: Vec<String> = crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes")
            .into_iter()
            .map(|(host, _)| host)
            .collect();
        assert!(
            !routes.iter().any(|host| host == "gone.example"),
            "the listener would still proxy for it: {routes:?}"
        );
        assert!(
            routes.iter().any(|host| host == "kept.example"),
            "and the one still granted was dropped too: {routes:?}"
        );
    }
}
