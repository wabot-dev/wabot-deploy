//! What an authority has asked another node to do.
//!
//! ## The queue is on the node giving the order
//!
//! An errand is written here and *collected* by the node it is for.
//! That is the whole delivery mechanism, and it is the direction that
//! works: a private node dials out over the certificate it already
//! trusts — the one it enrolled through — so nothing ever has to reach
//! it. Which is the reason private nodes exist.
//!
//! It also means the overlay is not in this path. The overlay is a data
//! plane: it exists so an edge can reach a *container* on another node.
//! Orders are control plane.
//!
//! ## An errand is an instruction, not a job
//!
//! The node that collects one writes its own local job for it. So there
//! is no distributed queue and no job routing — `deploy` still talks to
//! this node's containerd, whichever node that turns out to be. See
//! migration `0017`.
//!
//! ## Half of it is wired
//!
//! The authority's two endpoints hand errands over and take the answer
//! back. What is missing is the other end — the collecting node's cron,
//! and what a `host` errand *means* there: its own service row, its own
//! pull, its own local deploy job. That is what the `allow`s below name.

use serde::{Deserialize, Serialize};
use wabot::sqlite::rusqlite::{OptionalExtension, Row};
use wabot::sqlite::SqliteDatabase;

use super::NetworkResult;
use crate::infra::clock::now_ms;

/// What kind of instruction this is.
///
/// One today. The enum exists rather than a bare string because the
/// node reading it is running a different version than the node that
/// wrote it as often as not — an unrecognised kind has to be a value
/// the code can hold and refuse, not a parse failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Run this service here.
    Host,
    /// Serve this name from here, proxying to the replicas named.
    Edge,
    /// Keep a read-only copy of a database here.
    ///
    /// A kind of its own rather than a field on [`Kind::Host`], and the
    /// reason is what an older node would do with it: serde ignores a
    /// field it does not know, so a `host` errand carrying database
    /// arguments would be run as a plain container — a Postgres with no
    /// volume, initialising into a layer that is thrown away at the next
    /// deployment. It would look like it worked. An unknown *kind* is
    /// refused with a reason instead, which is what that machinery is
    /// for.
    Database,
    /// Be running this release.
    ///
    /// **Desired state, not a command**, which is what lets it travel the
    /// ordinary way: a node already on that release settles it as
    /// satisfied, so collecting it twice costs nothing and a node that was
    /// off when it was queued converges when it comes back. That is also
    /// why the version is a *tag* and not a URL — the node resolves it
    /// itself, against the same catalogue its own console reads.
    Manage,
    /// Do this once: restart, or take a backup.
    ///
    /// The opposite of the kind above, and separated from it for that
    /// reason rather than for tidiness. Nothing about "restart" is
    /// convergent — asked twice it happens twice — and the node cannot
    /// even settle it afterwards, because the restart takes the process
    /// that would have. So it is settled *before* it is obeyed, and the
    /// errand's own id is the idempotency key: see `carry_out`.
    Command,
    /// Answer DNS for this zone, with these records.
    Zone,
    /// Serve this certificate, and its key, for a name you answer for.
    Certificate,
    /// Keep a store of buckets here, with these buckets and keys.
    ///
    /// Its own kind rather than an engine on [`Kind::Database`], whose
    /// credentials and replication fields mean nothing to Garage. A node
    /// older than stores refuses an unknown kind with a sentence.
    Store,
    /// What this project runs on which node, so a container here reaches
    /// a service that has no copy here by its name.
    Directory,
    /// Anything this version does not know about.
    #[serde(other)]
    Unknown,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Edge => "edge",
            Self::Database => "database",
            Self::Manage => "manage",
            Self::Command => "command",
            Self::Zone => "zone",
            Self::Certificate => "certificate",
            Self::Store => "store",
            Self::Directory => "directory",
            Self::Unknown => "unknown",
        }
    }

    /// A kind from a newer node reads as [`Kind::Unknown`] rather than
    /// as a failure. The node refuses it with a reason the operator can
    /// act on — "that node is older than this instruction" — instead of
    /// dropping an errand nobody can explain.
    pub fn parse(text: &str) -> Self {
        match text {
            "host" => Self::Host,
            "edge" => Self::Edge,
            "database" => Self::Database,
            "manage" => Self::Manage,
            "command" => Self::Command,
            "zone" => Self::Zone,
            "certificate" => Self::Certificate,
            "store" => Self::Store,
            "directory" => Self::Directory,
            _ => Self::Unknown,
        }
    }
}

/// One instruction, as both ends see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Errand {
    pub id: String,
    pub kind: Kind,
    /// The kind's own arguments, still as JSON. This module knows the
    /// *shape* of an errand — both ends have to agree on that — and
    /// deliberately not what to do about one. Carrying and obeying are
    /// different jobs.
    pub payload: serde_json::Value,
}

/// The arguments of a [`Kind::Host`] errand: run this service here.
///
/// Everything the far node needs and nothing it can look up, because it
/// cannot look anything up — it has never heard of this project, this
/// service or this registry until the errand arrives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    /// What to call the project there. Its own project, with its own
    /// bridge and its own rows — nothing is shared, which is the whole
    /// model.
    pub project: String,
    pub service: String,
    /// Pinned by digest by whoever queued it. A tag would mean the two
    /// nodes could resolve the same errand to different bytes.
    pub image: String,
    /// The registry host in `image`. The far node stores the credential
    /// below against it — see `platform::registry_credentials`.
    pub registry: String,
    /// What to present there, when there is anything to present.
    ///
    /// **Absent for a registry that is not this node's own.** These
    /// used to be required, and what went into them was a token for
    /// *this* node's registry whatever host the image named — so
    /// placing `docker.io/library/postgres` on another node would have
    /// handed a wabot push token to Docker Hub. Nobody had placed a
    /// public image elsewhere, so nobody had; a database pulls from
    /// Docker Hub by default, so somebody would have.
    ///
    /// Omitted rather than sent empty. A node old enough to require
    /// them refuses the errand and says so, which is a reason somebody
    /// can act on — where an empty password is a pull that fails at the
    /// registry with an authentication error about a credential nobody
    /// meant to send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// What the container should listen on. `None` leaves it to the
    /// image's own declaration.
    #[serde(default)]
    pub port: Option<u16>,
    /// Every port the owner reaches the copy on: each one with a name, and
    /// each one published on the owner's own address.
    ///
    /// **`port` alone carried the first name and nothing else**, so a
    /// service published as raw TCP and placed on another node had no
    /// port bound for it there, and the owner had nothing to carry its
    /// published port to — an SSH port on a private node, found on
    /// node-0. `port` still travels beside it for a node older than this
    /// field, which then binds what it bound before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ports: Vec<u16>,
    /// Which copies of the service this node is to run, by the
    /// **service's** numbering rather than its own.
    ///
    /// A node given slots 2 and 3 runs slots 2 and 3, so the container
    /// ids match on both sides and a report about "slot 3" names one
    /// thing across the network. Defaulted for a payload written before
    /// this field existed, which meant exactly one copy.
    #[serde(default = "one_slot")]
    pub slots: Vec<u32>,

    /// Whether the service is meant to be running at all.
    ///
    /// **A stop has to travel.** Stopping a service took down the copies
    /// on the owning node and said nothing to the machines running the
    /// others, so a service the console showed as stopped went on serving
    /// traffic somewhere else — found on the test nodes. The owner had no
    /// way to say it: `slots: []` is a different instruction, meaning
    /// "take this service off that machine", and it deletes the rows
    /// there.
    ///
    /// So this is the intent and the slots are the placement. `false`
    /// stops what that node holds and **keeps** it, which is what makes
    /// starting the service again a matter of saying so rather than of
    /// placing every copy a second time.
    ///
    /// Defaulted to running for a payload written before the field
    /// existed: every errand ever queued asked for a deployment.
    #[serde(default = "running")]
    pub running: bool,

    /// The ceilings the copy runs under, in bytes and in millicores.
    ///
    /// **These did not travel, and that was a hole rather than an
    /// omission.** `Standby` has carried `memory_limit` since databases
    /// existed, and this — the errand every ordinary service goes out
    /// on — carried neither. So a copy placed on another node ran there
    /// with no `memory.max` and no `cpu.max` at all, free to take that
    /// machine; and because `Deployer::committed` sums the ceilings on
    /// the rows it holds, the copy did not even count against what that
    /// node had left to promise. The node had no idea it had promised
    /// anything.
    ///
    /// `None` is no ceiling, and it means that for both readings that
    /// can produce it: a payload written before this field existed
    /// carried none, and an owner older than every service being born
    /// with a ceiling may still have one without. The two collapse to the
    /// same correct action, which is what makes "absent" safe to write
    /// straight through.
    ///
    /// A node too old to know the fields ignores them and runs the copy
    /// the way it does today. That is a degradation somebody can see on
    /// the placement table beside the node's version, not a silent
    /// disagreement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_limit: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millicores: Option<u32>,
    /// And the disk the copy reserves there.
    ///
    /// **A reservation the far node writes down against itself**, not a
    /// bound it can enforce — there is nothing in a container's spec to
    /// write it into. It travels so that node's arithmetic counts the
    /// copy it is holding, and so the copy is charged to the same
    /// organisation's budget wherever it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_limit: Option<u64>,
    /// What the copy runs, when the owner chose rather than the image.
    ///
    /// Words, already split, so the far node never splits a line itself. A
    /// node older than [`COMMANDS_SINCE`] ignores them and runs the image's
    /// own, as it did before they existed; the form names those nodes rather
    /// than leave it to be found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrypoint: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<Vec<String>>,
    /// The directories the service keeps, which the far node makes on its
    /// own disk, one per copy, exactly as this node makes them for its own.
    ///
    /// **They did not travel**, so a service with a volume could not have
    /// a copy anywhere else: that copy would have started on an empty
    /// directory and looked as if it had lost everything. A development
    /// box on a private node lost its home at every deployment because of
    /// it — node-l1, 2026-12-05.
    ///
    /// The data stays on the node that wrote it. Nothing carries it to
    /// another, which is why a copy that keeps one is never moved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<KeptVolume>,
    /// Whether each line the copy writes is stamped, and how much of its
    /// log is kept.
    ///
    /// **Neither travelled**, and nothing said so: `try_deploy` read both
    /// off the service's row, which on the node holding the copy is a row
    /// this errand wrote, so a copy elsewhere wrote no timestamps whatever
    /// its owner's switch said and kept that node's own budget. Found by
    /// reading both paths side by side on 2026-12-09, not by anybody
    /// missing a timestamp. A node older than [`LOG_SETTINGS_SINCE`] reads
    /// past them, and the form names it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log_timestamps: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_budget: Option<u64>,
    /// Since when the service is to have started afresh, in milliseconds:
    /// a copy started before this is replaced.
    ///
    /// A deployment leaves alone a copy that already runs what this says,
    /// which is what lets it be said twice. So "start it again" is said
    /// here, as desired state — the way [`Manage`] says a release — and
    /// reaches every node holding a copy. Deploy used to restart the
    /// copies on the owner and tell nobody else. A node older than this
    /// field deploys at every instruction that arrives, and so restarts
    /// too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afresh_since: Option<i64>,
}

/// One directory a [`Host`] copy keeps, as the owner declared it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptVolume {
    /// The last component of the directory on the far node.
    pub name: String,
    /// Where it appears inside the container.
    pub path: String,
}

impl From<&crate::domain::entities::volume::Volume> for KeptVolume {
    fn from(volume: &crate::domain::entities::volume::Volume) -> Self {
        Self {
            name: volume.name.clone(),
            path: volume.path.clone(),
        }
    }
}

fn one_slot() -> Vec<u32> {
    vec![1]
}

fn running() -> bool {
    true
}

/// The arguments of a [`Kind::Edge`] errand: answer for this name here.
///
/// The upstreams come *with* the instruction rather than being looked
/// up: the node that placed the replicas knows where they are and
/// whether they answered, and an edge that discovered them would be a
/// second thing with an opinion about where a service is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edge {
    pub hostname: String,
    /// `host:port` per replica, and **one entry per replica** — a node
    /// running two copies appears twice, which is what makes a plain
    /// round-robin send it twice the requests.
    ///
    /// Each is an overlay address and a port bound to it, never a
    /// container's own: a bridge address is not unique across nodes.
    pub upstreams: Vec<String>,
    /// **The other nodes that answer for this name**, so this one can
    /// reach them.
    ///
    /// Two nodes enrolled by the same authority have never heard of each
    /// other and have no WireGuard session — the overlay is a star. The
    /// owner is the only one that knows the whole set, so the set travels,
    /// exactly as a standby's primary peer does. What it is *for* is the
    /// HTTP-01 challenge: a token lives in the ordering node's own table
    /// and the authority may ask any address the name resolves to.
    ///
    /// Absent in an errand written by an older node, which is why it
    /// defaults: reconciliation re-dispatches at boot and the field
    /// arrives then.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peers: Vec<Peer>,
    /// What the co-edges of this name authenticate to each other with,
    /// minted by the owner. It authorizes one thing: writing a challenge
    /// answer for this name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// When the name is a redirect, the hostname it sends requests to, and
    /// then the node answers with that instead of proxying. A node older
    /// than redirects does not read it and proxies the name to the service,
    /// which serves the site there rather than sending people elsewhere —
    /// the redirect it was not told about, and nothing broken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_to: Option<String>,
    /// Who may reach the name, as the owner's list says: addresses and
    /// ranges, and empty for nobody.
    ///
    /// `None` is an owner older than allowlists, and its names are served
    /// as they were — which is not the same as an empty list. Reading
    /// absent as empty would close every name the moment an edge updated
    /// ahead of its owner. The other direction is the dangerous one: an
    /// edge older than allowlists does not read this and serves everyone,
    /// so the owner sends a restricted name only to an edge that reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed: Option<Vec<String>>,
    /// For a store's name, where its public reads go — empty for a store's
    /// own name or a private bucket's — and absent for every other name. An
    /// edge older than this sends every request to the S3 API, where a
    /// signed one works and a public read is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub s3_public: Option<Vec<String>>,
    /// The name is held here — its claim, its certificate, the answers to
    /// its challenges — and nothing is proxied for it: a database's, which
    /// speaks its own protocol on its published port. A node older than
    /// this proxies HTTP to the database, where nothing can answer it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unrouted: bool,
}

/// The arguments of a [`Kind::Directory`] errand: every copy of every
/// service in one project, by node.
///
/// Asks for no capability: it adds nothing to run, only says where what is
/// already this project's runs. **Empty is a withdrawal** — the node no
/// longer holds anything of the project, or the project no longer spans
/// two nodes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directory {
    pub project: String,
    /// The overlay addresses that may open a door into this project's
    /// copies: the nodes holding one, the owner among them.
    pub members: Vec<String>,
    pub services: Vec<Listed>,
    /// Where the project's containers may connect past its own network, as
    /// the owner's console reads it. Absent from a withdrawal, which says
    /// nothing about the project, and from an owner older than
    /// [`EGRESS_SINCE`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<String>,
    /// The overlay addresses of the nodes the project leaves through, read
    /// only beside `egress`: empty is each copy through its own node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exits: Vec<String>,
}

/// One service, as the nodes that hold none of it need to know it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listed {
    pub service: String,
    /// The qualified name the containers beside it resolve, built where
    /// the service is administered.
    #[serde(default)]
    pub qualified: Option<String>,
    pub ports: Vec<u16>,
    /// A database's: its copy in this slot takes the name, and the rest
    /// take `<name>-ro`.
    #[serde(default)]
    pub primary_slot: Option<u32>,
    pub copies: Vec<Copy>,
}

/// One copy of a service: the overlay address of the node running it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copy {
    pub node: String,
    pub slot: u32,
}

/// The first release with a door, and so the first a directory is sent to
/// or a copy is listed on: an older node would refuse the kind, and a copy
/// there has nothing to answer the door.
pub const DIRECTORY_SINCE: &str = "0.44.0";

pub fn opens_doors(version: Option<&str>) -> bool {
    at_least(version, DIRECTORY_SINCE)
}

/// The first release that enforces the destinations a directory carries.
/// A node older than this runs a project's copies with no list at all, so
/// a list that is not anywhere is refused while one holds a copy.
pub const EGRESS_SINCE: &str = "0.44.0";

pub fn enforces_egress(version: Option<&str>) -> bool {
    at_least(version, EGRESS_SINCE)
}

/// The first release whose edges read [`Edge::allowed`].
pub const ALLOWLISTS_SINCE: &str = "0.35.0";

/// The first release that holds a store of buckets for another node.
pub const STORES_SINCE: &str = "0.38.0";

/// Whether a node reporting `version` can hold a store, with an unknown
/// version taken for one that cannot: it would refuse the errand and the
/// store would wait there for ever.
pub fn holds_stores(version: Option<&str>) -> bool {
    at_least(version, STORES_SINCE)
}

/// The first release that knows the Valkey engine. An older node reads the
/// row as an engine it does not know and refuses it, so a database placed
/// there waits for that node for ever.
pub const VALKEY_SINCE: &str = "0.37.0";

/// Whether a node reporting `version` reads [`Edge::allowed`]. A version
/// nobody reported, or one that does not parse, is taken for one that
/// does not: guessing wrong that way withholds a name, the other way
/// serves it to everyone.
pub fn reads_allowlists(version: Option<&str>) -> bool {
    at_least(version, ALLOWLISTS_SINCE)
}

/// Whether a node reporting `version` can hold a Valkey database, with an
/// unknown version taken for one that cannot, for the reason above.
pub fn knows_valkey(version: Option<&str>) -> bool {
    at_least(version, VALKEY_SINCE)
}

/// The first release that reads [`Host::log_timestamps`] and
/// [`Host::log_budget`]. It has to be the version this ships in.
pub const LOG_SETTINGS_SINCE: &str = "0.50.0";

pub fn keeps_log_settings(version: Option<&str>) -> bool {
    at_least(version, LOG_SETTINGS_SINCE)
}

/// The first release that reads [`Database::users`]. A node older than it
/// holds a primary nobody but its administrator can log in to, so a user
/// is refused for a database whose primary is there. It has to be the
/// version this ships in.
pub const USERS_SINCE: &str = "0.53.0";

pub fn makes_users(version: Option<&str>) -> bool {
    at_least(version, USERS_SINCE)
}

/// The first release that runs [`Host::entrypoint`] and [`Host::command`].
pub const COMMANDS_SINCE: &str = "0.41.0";

pub fn runs_chosen_commands(version: Option<&str>) -> bool {
    at_least(version, COMMANDS_SINCE)
}

/// The first release that keeps [`Host::volumes`]. An older node reads
/// past them and starts the copy on an empty directory, so a copy that
/// keeps one is refused there. It has to be the version this ships in.
pub const VOLUMES_SINCE: &str = "0.48.0";

pub fn keeps_volumes(version: Option<&str>) -> bool {
    at_least(version, VOLUMES_SINCE)
}

/// The first release whose door follows a copy's log for the node that
/// placed it. An older one answers a reading and nothing after it.
pub const FOLLOWS_LOGS_SINCE: &str = "0.45.0";

pub fn follows_logs(version: Option<&str>) -> bool {
    at_least(version, FOLLOWS_LOGS_SINCE)
}

/// The first release that keeps what its copies measured and answers for
/// them. It has to be the version this ships in.
pub const HISTORY_SINCE: &str = "0.45.0";

pub fn keeps_history(version: Option<&str>) -> bool {
    at_least(version, HISTORY_SINCE)
}

fn at_least(version: Option<&str>, since: &str) -> bool {
    use crate::infra::update::github::Version;
    match (version.and_then(Version::parse), Version::parse(since)) {
        (Some(version), Some(since)) => version >= since,
        _ => false,
    }
}

/// One co-edge of a name, and everything needed to reach it.
///
/// Address and key so a WireGuard session can exist at all; the authority
/// because `call::to_node` verifies rather than merely encrypting, and a
/// private node's certificate has no public root that would vouch for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub node_id: String,
    /// For a log line somebody reads. Never a decision.
    pub name: String,
    pub overlay_ip: String,
    pub public_key: String,
    pub ca_pem: String,
}

fn store() -> String {
    "store".to_string()
}

/// The arguments of a [`Kind::Database`] errand: hold these copies here.
///
/// Everything the far node needs and nothing it can look up. It has
/// never heard of this database, and — unlike a `host` errand — it
/// cannot work out from its own rows **where the primary answers**, nor,
/// when it holds the primary, **who may follow it**.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Database {
    pub project: String,
    pub service: String,
    /// Pinned by whoever queued it, like a `host` errand's.
    pub image: String,
    pub registry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,

    /// The ceiling, in bytes. Sent rather than chosen there: a copy that
    /// ran with different settings from its primary would be a different
    /// database wearing the same name.
    pub memory_limit: u64,
    pub engine: String,
    pub version: String,
    /// `store` or `cache`. An owner older than modes sends none, and every
    /// database it had was a store.
    #[serde(default = "store")]
    pub mode: String,

    /// The credentials, in full. A standby is seeded by connecting to
    /// the primary as the replication role, and it serves reads to
    /// clients that authenticate as the ordinary one — so it needs both,
    /// and both have to be the *same* as the primary's or the copy is
    /// not the same database.
    pub database_name: String,
    pub admin_user: String,
    pub admin_password: String,
    pub replication_user: String,
    pub replication_password: String,

    /// Where the primary answers, as `host:port` — an overlay address and
    /// a port bound to it. Never a container's own: a bridge address
    /// names a different container on every machine, which is the rule
    /// phase 7 already learned. Empty when the receiving node holds the
    /// primary itself.
    pub primary: String,
    /// Which copies to hold, in the **service's** numbering. The
    /// primary's slot among them is the receiving node's to run as the
    /// primary; an older node refuses that with a sentence.
    pub slots: Vec<u32>,
    pub primary_slot: u32,
    /// Who may follow the primary, as CIDRs: the overlay address of every
    /// other node holding a standby. Read only by the node holding the
    /// primary, whose rows say nothing about where the standbys are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replication_from: Vec<String>,
    /// The **owner's** domain, so the copy answers to the database's own
    /// qualified name rather than to one built from the holding node's.
    ///
    /// Without it the same database had a different long name on every
    /// machine that held a copy, each with its own certificate — so no
    /// single connection string reached it, which is the whole point of
    /// a qualified name. Absent when the owner has no domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualified_domain: Option<String>,
    /// The name itself, chosen or derived, as the owner computes it. A
    /// chosen one lives on the owner's port row, which never travels, and
    /// `qualified_domain` can only rebuild the derived one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The owner publishes it on a port: one it opens on itself, which the
    /// name resolves to, and forwards here over the overlay. Read only by
    /// the node holding the primary, which has to admit clients that do not
    /// come from inside the project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub published: bool,

    /// Whether the database is meant to be running. The same field a
    /// `host` errand carries and for the same reason — a stopped service
    /// whose copies went on running was the bug — and it matters more
    /// here: a standby left following a primary that is meant to be down
    /// is a copy nobody is watching.
    #[serde(default = "running")]
    pub running: bool,

    /// What a `host` errand carries and this one did not: a database's
    /// copy on another node ran under the half core it was born with
    /// whatever its owner set, wrote no timestamps and kept that node's
    /// own log budget. Absent from an owner older than these, and a node
    /// older than these reads past them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millicores: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_limit: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log_timestamps: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_budget: Option<u64>,
    /// When the database was last asked to start afresh: a copy started
    /// before it is replaced. See [`Host::afresh_since`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afresh_since: Option<i64>,
    /// Its users beside the administrator, whole, for the node holding
    /// the primary to write into the running server: one that is absent
    /// is dropped there. `None` is nothing said — a node holding only a
    /// standby, or an owner older than [`USERS_SINCE`] — and nothing is
    /// touched, where an empty list takes every one away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub users: Option<Vec<DatabaseUser>>,
}

/// One user of a database, as the node holding its primary is told it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatabaseUser {
    pub name: String,
    pub password: String,
    /// `read`, `write` or `all`. One a node cannot read is given the
    /// least.
    pub access: String,
}

/// The arguments of a [`Kind::Store`] errand: keep this store here.
///
/// **The whole store, every time**: its secrets, every bucket and every
/// key, as a zone errand carries its records. The node holding it keeps
/// nothing of its own about them, so it never holds a version the owner
/// does not, and a bucket or key the owner removed is removed there by
/// being absent. Buckets and keys are matched by name, because their ids
/// are each node's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Store {
    pub project: String,
    pub service: String,
    pub image: String,
    pub version: String,
    #[serde(default)]
    pub memory_limit: Option<u64>,
    #[serde(default)]
    pub disk_limit: Option<u64>,
    pub rpc_secret: String,
    pub admin_token: String,
    /// What its buckets are subdomains of, which Garage has to be told to
    /// find a bucket by the name it was asked at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Empty takes the store off that node: the owner deleted it.
    pub slots: Vec<u32>,
    #[serde(default = "running")]
    pub running: bool,
    #[serde(default)]
    pub buckets: Vec<StoreBucket>,
    #[serde(default)]
    pub keys: Vec<StoreKey>,
    /// As [`Database::cpu_millicores`] and the three after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millicores: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub log_timestamps: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_budget: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub afresh_since: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreBucket {
    pub name: String,
    pub max_size: u64,
    /// Absent from an owner on 0.38.0, where a bucket was public exactly
    /// when it had a name for it.
    #[serde(default)]
    pub public: bool,
    /// A name of its own it is also read at without a signature. The route
    /// is the owner's; the holder needs it as the bucket's alias in Garage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_hostname: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cors_origins: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expire_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abort_uploads_days: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreKey {
    /// The bucket it opens, by name.
    pub bucket: String,
    pub name: String,
    pub access_key_id: String,
    pub secret_key: String,
    /// `read_write` or `read_only`.
    pub access: String,
}

/// The arguments of a [`Kind::Zone`] errand: answer DNS for this zone.
///
/// **The whole zone, every time**, like an edge errand's upstreams: the
/// receiving node keeps nothing of its own about it, so it can never hold a
/// version the owner does not. And the name servers travel **by name**,
/// because the other nodes that answer for it may be machines this one has
/// never heard of — the same reason an edge errand carries its peers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zone {
    pub name: String,
    pub serial: u32,
    pub default_ttl: u32,
    #[serde(default)]
    pub records: Vec<ZoneRecord>,
    #[serde(default)]
    pub name_servers: Vec<String>,
    /// Stop answering for it. Its own field rather than an empty list,
    /// because a zone with no records is a real zone: it still answers
    /// with its SOA and its name servers.
    #[serde(default)]
    pub withdrawn: bool,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Certificate {
    pub name: String,
    pub cert_pem: String,
    pub key_pem: String,
    /// For a database this node holds a copy of, rather than a name it
    /// answers for as an edge — so it is `store` that admits it, and the
    /// copy that serves it rather than the edge.
    ///
    /// Its own instruction rather than a field of the database's, because
    /// every database instruction redeploys the copy, and a renewal handed
    /// to a running server is a signal where a redeployment is a restart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub database: bool,
}

impl std::fmt::Debug for Certificate {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Certificate")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneRecord {
    pub name: String,
    pub kind: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u16>,
    pub ttl: u32,
}

/// The arguments of a [`Kind::Manage`] errand: be on this release.
///
/// One field, and it is a **tag** rather than a URL and a checksum. The
/// node resolves it against the catalogue its own console reads, which
/// keeps one answer to "what is v0.7.1" per machine and means a release
/// that published no build *that* node can install is refused there,
/// with the reason, instead of downloading something it cannot run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manage {
    /// As GitHub names it — `v0.7.1`. Compared against what the node is
    /// running, which is how this stays convergent.
    pub version: String,
}

/// The arguments of a [`Kind::Command`] errand: do this once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub action: Action,
}

/// The one-off things a node can be asked to do to itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Restart the service. Not "reboot the machine" — this replaces the
    /// process, and containerd keeps the containers running through it.
    Restart,
    /// Take a backup now, wherever this node's own plan sends them.
    BackUp,
    /// An action a newer node knows about. A value rather than a parse
    /// failure, for the reason [`Kind::Unknown`] is one: the node has to
    /// be able to *read* the instruction in order to refuse it with a
    /// sentence about versions.
    #[serde(other)]
    Unknown,
}

impl Action {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Restart => "restart",
            Self::BackUp => "back-up",
            Self::Unknown => "unknown",
        }
    }
}

/// An errand and what became of it, for the page that lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub node_id: String,
    pub kind: Kind,
    /// What it was about, as it was queued.
    ///
    /// Carried on the record because the page that lists errands has to
    /// say *which* one: "an edge errand to that node" is not an answer
    /// when the same node serves two of this service's names, and the
    /// row somebody is looking at is about one of them.
    pub payload: serde_json::Value,
    pub created_at: i64,
    pub taken_at: Option<i64>,
    pub done_at: Option<i64>,
    pub error: Option<String>,
}

/// Read by the page that will list errands, and by the tests that
/// pin what settling means.
#[allow(dead_code)]
impl Record {
    pub fn done(&self) -> bool {
        self.done_at.is_some()
    }

    /// Whether it finished badly. A failure is an *answer* — the state
    /// worth worrying about is one that never came back at all.
    pub fn failed(&self) -> bool {
        self.error.is_some()
    }
}

/// What this instruction asks permission for, if anything.
///
/// One definition, because it is now asked twice: by `carry_out` before
/// obeying, and at the door in `api::asked` — a refusal for lack of
/// permission needs nothing but a local read, and putting it in the answer
/// is what makes it reach the node that asked. Two copies of this map
/// would let the door and the obeying disagree, and the disagreement would
/// be an errand accepted and then refused, which is exactly the state this
/// came out of.
///
/// **A withdrawal needs no permission.** An edge errand with no upstreams
/// is "stop answering for this name", and consent is for taking work on,
/// not for putting it down — a node that revoked a grant is often revoking
/// it *because* something changed, and refusing the message that cleans up
/// leaves a claim, a route and a certificate order behind.
pub fn consent_for(
    kind: Kind,
    payload: &serde_json::Value,
) -> Option<crate::domain::values::capability::Capability> {
    match kind {
        Kind::Host => Some(crate::domain::values::capability::Capability::Host),
        // `Store`, not `Host`: keeping somebody's data is a different
        // favour from running somebody's container.
        Kind::Database => Some(crate::domain::values::capability::Capability::Store),
        // Neither: looking after the machine is not carrying somebody's
        // work, which is why this capability exists at all.
        Kind::Manage | Kind::Command => Some(crate::domain::values::capability::Capability::Manage),
        Kind::Edge => {
            let withdrawing = serde_json::from_value::<Edge>(payload.clone())
                .map(|edge| edge.upstreams.is_empty())
                // Unreadable is not a withdrawal: something that cannot be
                // parsed must not slip past the check by being broken.
                .unwrap_or(false);
            (!withdrawing).then_some(crate::domain::values::capability::Capability::Edge)
        }
        Kind::Zone => {
            let withdrawing = serde_json::from_value::<Zone>(payload.clone())
                .map(|zone| zone.withdrawn)
                .unwrap_or(false);
            (!withdrawing).then_some(crate::domain::values::capability::Capability::Dns)
        }
        Kind::Certificate => match serde_json::from_value::<Certificate>(payload.clone()) {
            Ok(certificate) if certificate.database => {
                Some(crate::domain::values::capability::Capability::Store)
            }
            _ => Some(crate::domain::values::capability::Capability::Edge),
        },
        Kind::Store => Some(crate::domain::values::capability::Capability::Store),
        Kind::Directory => None,
        Kind::Unknown => None,
    }
}

/// Ask a node to do something, once.
///
/// No subject and no comparison, unlike [`queue_if_changed`]: this is for
/// an instruction that is an *event* — see `Kind::Command`. Asking twice
/// is two errands on purpose, and what stops the same asking being obeyed
/// twice is its id.
/// Tell a node to stop answering for a name: an edge errand with nothing
/// behind it, which needs no grant on the far side.
pub async fn withdraw_name(
    database: &SqliteDatabase,
    node_id: &str,
    hostname: &str,
) -> NetworkResult<Errand> {
    let payload = serde_json::to_value(Edge {
        hostname: hostname.to_string(),
        upstreams: Vec::new(),
        peers: Vec::new(),
        secret: None,
        redirect_to: None,
        allowed: None,
        s3_public: None,
        unrouted: false,
    })
    .unwrap_or_default();
    queue(database, node_id, Kind::Edge, &payload).await
}

/// The names each node was last told to answer for, by the newest edge
/// errand about each: a withdrawal, or one never collected that said to
/// serve, counts for what it says.
pub async fn names_told(database: &SqliteDatabase) -> NetworkResult<Vec<(String, String)>> {
    let rows: Vec<(String, String)> = database
        .read(|connection| {
            connection
                .prepare(
                    "SELECT \"node_id\", \"payload\" FROM errand WHERE \"kind\" = 'edge' \
                     ORDER BY \"created_at\" DESC, \"rowid\" DESC",
                )?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect()
        })
        .await?;
    let mut seen = std::collections::BTreeSet::new();
    let mut serving = Vec::new();
    for (node, payload) in rows {
        let Ok(edge) = serde_json::from_str::<Edge>(&payload) else {
            continue;
        };
        if seen.insert((node.clone(), edge.hostname.clone())) && !edge.upstreams.is_empty() {
            serving.push((node, edge.hostname));
        }
    }
    Ok(serving)
}

pub async fn queue(
    database: &SqliteDatabase,
    node_id: &str,
    kind: Kind,
    payload: &serde_json::Value,
) -> NetworkResult<Errand> {
    queue_about(database, node_id, kind, None, payload).await
}

pub async fn queue_about(
    database: &SqliteDatabase,
    node_id: &str,
    kind: Kind,
    subject: Option<&str>,
    payload: &serde_json::Value,
) -> NetworkResult<Errand> {
    let errand = Errand {
        id: format!("er-{}", wabot::prelude::password::generate(12)),
        kind,
        payload: payload.clone(),
    };

    // Ring the node's doorbell — from here, not from the callers.
    //
    // Twice in one afternoon an instruction was correct and unsent because
    // the *trigger* was the part left out, so a doorbell each call site had
    // to remember would be that bug with a new name. Spawned and ignored:
    // the errand is queued either way and the fifteen-second loop is what
    // guarantees delivery. This only removes the waiting.
    ring(database, node_id).await;

    let (id, node, kind) = (
        errand.id.clone(),
        node_id.to_string(),
        errand.kind.as_str().to_string(),
    );
    let (body, about) = (payload.to_string(), subject.map(str::to_string));
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO errand \
                   (\"id\", \"node_id\", \"kind\", \"payload\", \"subject\", \"created_at\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (id, node, kind, body, about, now_ms()),
            )?;
            Ok(())
        })
        .await?;

    Ok(errand)
}

/// Take an errand a node this one enrolled has handed over.
///
/// **The direction the model did not have.** Collection asks a node's
/// *authorities*, so an errand addressed to an authority would never be
/// asked for — and there was no way for a joined node to say "you do
/// this" at all. It could only ever be told. What made that show was a
/// service on the Alpine node whose owner ticked the Ubuntu node's box:
/// the errand sat pending for five days and the name was served by
/// nobody.
///
/// Queued, not carried out. The handler that receives one is an HTTP
/// request that can time out and be retried, and what carrying out an
/// errand does is write rows and start deployments — so it belongs on
/// this node's own pass, at this node's own pace, where every other
/// errand it obeys is already carried out. That is the same "obeying is
/// local" this has said since phase 3.
///
/// Addressed to this node, with the asker recorded beside it: what
/// obeying decides is asked of *them* — whether this node agreed to that
/// capability for them, and whose service the rows belong to.
pub async fn accept(
    database: &SqliteDatabase,
    me: &str,
    from: &str,
    kind: Kind,
    payload: &serde_json::Value,
) -> NetworkResult<Errand> {
    let errand = Errand {
        id: format!("er-{}", wabot::prelude::password::generate(12)),
        kind,
        payload: payload.clone(),
    };

    let (id, node, asker, kind) = (
        errand.id.clone(),
        me.to_string(),
        from.to_string(),
        errand.kind.as_str().to_string(),
    );
    let body = payload.to_string();
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO errand \
                   (\"id\", \"node_id\", \"from_node_id\", \"kind\", \"payload\", \"created_at\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (id, node, asker, kind, body, now_ms()),
            )?;
            Ok(())
        })
        .await?;

    Ok(errand)
}

/// The errands this node has to carry out itself, and who asked for
/// each.
///
/// The wire [`waiting`] cannot answer this: it hands an errand to the
/// node that dialled, which already knows who it is talking to. Here
/// both ends are rows in one database and "who asked" is the only thing
/// that says whether this is somebody else's service or this node's own.
///
/// `None` for the asker means this node queued it, which is every row
/// written before the column existed and is exactly true of them.
pub async fn waiting_here(
    database: &SqliteDatabase,
    me: &str,
) -> NetworkResult<Vec<(Errand, Option<String>)>> {
    let node = me.to_string();
    type Row = (String, String, String, Option<String>);
    let rows: Vec<Row> = database
        .read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT \"id\", \"kind\", \"payload\", \"from_node_id\" FROM errand \
                 WHERE \"node_id\" = ?1 AND \"done_at\" IS NULL \
                 ORDER BY \"created_at\", \"rowid\"",
            )?;
            let rows: wabot::sqlite::rusqlite::Result<Vec<Row>> = statement
                .query_map([node], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })?
                .collect();
            rows
        })
        .await?;

    Ok(rows
        .into_iter()
        .map(|(id, kind, payload, from)| {
            (
                Errand {
                    id,
                    kind: Kind::parse(&kind),
                    payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
                },
                from,
            )
        })
        .collect())
}

/// Ask a node to do something, unless it was already asked the same
/// thing.
///
/// **Because a database's errands are recomputed rather than emitted.**
/// Every other errand is queued by somebody pressing a button, once. A
/// database's cannot be: the port its primary answers on comes out of
/// the other node's port space and arrives home on a report, so the
/// instruction has to be rebuilt whenever the facts settle — and a pass
/// that rebuilt it every fifteen seconds would queue an errand every
/// fifteen seconds.
///
/// `subject` is what the instruction is about, so "the same thing" is
/// answerable: one node can hold standbys of two databases, and the most
/// recent errand of a kind is not enough to tell them apart.
///
/// An unchanged payload is skipped only when the last one was not refused
/// and did not go up to an authority — see [`would_change`], which says
/// why both of those are sent again.
pub async fn queue_if_changed(
    database: &SqliteDatabase,
    node_id: &str,
    kind: Kind,
    subject: &str,
    payload: &serde_json::Value,
) -> NetworkResult<Option<Errand>> {
    let handed_up = super::is_authorised(database, node_id).await;
    let errand = Errand {
        id: format!("er-{}", wabot::prelude::password::generate(12)),
        kind,
        payload: payload.clone(),
    };
    let (id, node, about, body, said) = (
        errand.id.clone(),
        node_id.to_string(),
        subject.to_string(),
        payload.to_string(),
        payload.clone(),
    );
    // The last instruction is read inside the write that queues the next
    // one: two callers that each read first and inserted after both saw
    // "nothing said yet" and both queued.
    let queued = database
        .write(move |connection| {
            let last = last_about(connection, &node, &about)?;
            if !says_something_new(kind, last, handed_up, &said) {
                return Ok(false);
            }
            connection.execute(
                "INSERT INTO errand \
                   (\"id\", \"node_id\", \"kind\", \"payload\", \"subject\", \"created_at\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (id, node, kind.as_str(), body, about, now_ms()),
            )?;
            Ok(true)
        })
        .await?;
    if !queued {
        return Ok(None);
    }
    ring(database, node_id).await;
    Ok(Some(errand))
}

/// Whether this says something the last instruction about `subject` did
/// not — the decision [`queue_if_changed`] makes, for a caller that has
/// to spend something before it sends.
pub async fn would_change(
    database: &SqliteDatabase,
    node_id: &str,
    kind: Kind,
    subject: &str,
    payload: &serde_json::Value,
) -> NetworkResult<bool> {
    let handed_up = super::is_authorised(database, node_id).await;
    let (node, about) = (node_id.to_string(), subject.to_string());
    let last = database
        .read(move |connection| last_about(connection, &node, &about))
        .await?;
    Ok(says_something_new(kind, last, handed_up, payload))
}

/// Every node that was ever told something about `subject`.
pub async fn told_about(database: &SqliteDatabase, subject: &str) -> NetworkResult<Vec<String>> {
    let subject = subject.to_string();
    Ok(database
        .read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT DISTINCT \"node_id\" FROM errand WHERE \"subject\" = ?1 ORDER BY 1",
            )?;
            let nodes: wabot::sqlite::rusqlite::Result<Vec<String>> =
                statement.query_map([subject], |row| row.get(0))?.collect();
            nodes
        })
        .await?)
}

fn last_about(
    connection: &wabot::sqlite::rusqlite::Connection,
    node_id: &str,
    subject: &str,
) -> wabot::sqlite::rusqlite::Result<Option<(String, Option<String>)>> {
    // The tie-break is not decoration: two errands for one subject can
    // land in the same millisecond — a retry right after a refusal does,
    // and so does a test — and `created_at` alone then makes "the last
    // one" whichever row the reader happened to see first. `rowid` is the
    // order they were inserted in.
    connection
        .query_row(
            "SELECT \"payload\", \"error\" FROM errand \
             WHERE \"node_id\" = ?1 AND \"subject\" = ?2 \
             ORDER BY \"created_at\" DESC, \"rowid\" DESC LIMIT 1",
            (node_id, subject),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
}

fn says_something_new(
    kind: Kind,
    last: Option<(String, Option<String>)>,
    handed_up: bool,
    payload: &serde_json::Value,
) -> bool {
    // **A refused instruction was not carried out, so saying it again is
    // not repetition.** Only a *successful* or still-pending one silences
    // this. Without that, fixing the reason for a refusal changed nothing:
    // the payload was identical, so nothing was ever sent again, and the
    // operator had to alter something irrelevant to force it. Found on the
    // real network — an edge errand refused for a grant that was missing,
    // and then nothing, because the instruction had not changed.
    //
    // It cannot loop: this is called when something happens — a
    // deployment, a placement, a boot — and not on a timer, so a refusal
    // that stays refused costs one errand per event and each one carries
    // its reason.
    // **And "delivered" is not "done" when the reader is an authority.**
    // An errand for a node that *collects* is settled by that node, over
    // the wire, with what happened — so a finished one really was carried
    // out and saying it again is repetition. An errand *handed up* to an
    // authority is settled the moment the call returns 200: all that means
    // is that it arrived. What the far side then did with it never travels
    // back, so a finished row on this side is not evidence of anything.
    //
    // Measured on the real network, and it was a silent dead end: the
    // instruction was accepted, refused there for a grant that had never
    // been written, and marked delivered here. Fixing the grant changed
    // nothing — same payload, same "done" — so it was never sent again,
    // through a restart and two deployments.
    //
    // This is bounded by events and not by a timer: `tell_edges` runs on a
    // deployment, a placement, a boot. One duplicate per event on the far
    // side, where carrying it out is idempotent, against an instruction
    // that otherwise never arrives.
    let Some((last, failed)) = last else {
        return true;
    };
    if failed.is_some() || handed_up {
        return true;
    }
    serde_json::from_str::<serde_json::Value>(&last)
        .ok()
        .map(|last| what_it_says(kind, &last))
        != Some(what_it_says(kind, payload))
}

/// An instruction without the registry credential it travels with.
///
/// The credential is how a `host` instruction is carried out, not what
/// it asks for, and a fresh one is minted each time one is sent — so an
/// instruction compared with it would never be the same twice. Only for
/// `host`: an edge's `secret` is the relay secret its co-edges share,
/// and a change to that is a change to the instruction.
fn what_it_says(kind: Kind, payload: &serde_json::Value) -> serde_json::Value {
    let mut payload = payload.clone();
    if kind == Kind::Host {
        if let Some(fields) = payload.as_object_mut() {
            fields.remove("username");
            fields.remove("secret");
        }
    }
    payload
}

/// The project whose registry credential that node was handed last, for
/// this registry.
///
/// A node keeps one credential per registry and a token pulls from one
/// project, so the last one sent is the one it pulls everything from
/// this registry with. A refused instruction is not counted: it may
/// have been refused before the credential was stored.
pub async fn credential_last_sent(
    database: &SqliteDatabase,
    node_id: &str,
    registry: &str,
) -> NetworkResult<Option<String>> {
    let (node, registry) = (node_id.to_string(), registry.to_string());
    Ok(database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT json_extract(\"payload\", '$.project') FROM errand \
                     WHERE \"node_id\" = ?1 AND \"error\" IS NULL \
                       AND json_extract(\"payload\", '$.registry') = ?2 \
                       AND json_extract(\"payload\", '$.secret') IS NOT NULL \
                     ORDER BY \"created_at\" DESC, \"rowid\" DESC LIMIT 1",
                    (node, registry),
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
        })
        .await?
        .flatten())
}

/// Tell a node there is something for it, if this node can reach it.
///
/// Quiet about everything: a node with no overlay address, no authority of
/// this node's on file, or a tunnel that is down is a node that will find
/// out on its next pass — which is the design, not a failure. The ring is
/// the difference between fifteen seconds and none.
pub async fn ring(database: &SqliteDatabase, node_id: &str) {
    let (Ok(Some(node)), Ok(Some(me))) = (
        super::find(database, node_id).await,
        super::me(database).await,
    ) else {
        return;
    };
    if node.overlay_ip.is_none() || node.ca_pem.is_none() {
        return;
    }
    // Never itself. An errand this node queued for its own row is
    // collected by `from_here` in the same pass, and dialling the overlay
    // to tell itself something would be a call it then refuses — this
    // node holds no credential for itself, because nobody ever gave it
    // one.
    if node.id == me.id {
        return;
    }

    // What that node knows this one by. **The doorbell is authenticated
    // now**, which it could not be until a node had a credential for the
    // direction that dials *in* — see migration `0049`. A node too old to
    // have sent one is rung with nothing and refuses, which costs the
    // fifteen seconds the loop was always allowed to take.
    let secret = super::credential_to(database, node_id).await;

    // Not awaited to completion by the caller's clock: whoever queued this
    // is usually a request somebody is waiting on, and the ring is worth
    // milliseconds to them and nothing at all if the far node is asleep.
    let path = format!("/api/network/wake/{}", me.id);
    tokio::spawn(async move {
        match super::call::to_node(&node, &path, Some(String::new()), secret.as_deref()).await {
            Ok(status) => tracing::debug!(node = %node.id, %status, "rang"),
            Err(error) => tracing::debug!(node = %node.id, %error, "could not ring"),
        }
    });
}

/// What is waiting for a node, oldest first.
///
/// Handing the same errand over twice is normal and deliberate: a node
/// that collected one and then died has to be given it again, and there
/// is no way to tell that case from a slow one. So collecting is not
/// what settles an errand — saying it is finished is.
pub async fn waiting(database: &SqliteDatabase, node_id: &str) -> NetworkResult<Vec<Errand>> {
    let node = node_id.to_string();
    let rows: Vec<(String, String, String)> = database
        .read(move |connection| {
            let mut statement = connection.prepare(
                "SELECT \"id\", \"kind\", \"payload\" FROM errand \
                 WHERE \"node_id\" = ?1 AND \"done_at\" IS NULL \
                 ORDER BY \"created_at\", \"rowid\"",
            )?;
            let rows: wabot::sqlite::rusqlite::Result<Vec<(String, String, String)>> = statement
                .query_map([node], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect();
            rows
        })
        .await?;

    let ids: Vec<String> = rows.iter().map(|(id, _, _)| id.clone()).collect();
    if !ids.is_empty() {
        mark_taken(database, &ids).await?;
    }

    Ok(rows
        .into_iter()
        .map(|(id, kind, payload)| Errand {
            id,
            kind: Kind::parse(&kind),
            // A payload that will not parse is handed over as null
            // rather than dropped: the node refuses it and says so,
            // which is a reason somebody can act on. Silently skipping
            // it would be an errand that never arrives and never fails.
            payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        })
        .collect())
}

async fn mark_taken(database: &SqliteDatabase, ids: &[String]) -> NetworkResult<()> {
    let ids = ids.to_vec();
    database
        .write(move |connection| {
            for id in ids {
                connection.execute(
                    "UPDATE errand SET \"taken_at\" = ?2 WHERE \"id\" = ?1",
                    (id, now_ms()),
                )?;
            }
            Ok(())
        })
        .await?;
    Ok(())
}

/// Record how it went.
///
/// Both outcomes settle it. An errand that failed is finished — the
/// authority knows, with the reason — and retrying is a new errand
/// somebody asked for, not this one quietly coming back.
///
/// Scoped to the node it belongs to, so one node cannot settle
/// another's errand by guessing an id.
pub async fn settle(
    database: &SqliteDatabase,
    node_id: &str,
    id: &str,
    error: Option<&str>,
) -> NetworkResult<bool> {
    let (id, node, error) = (
        id.to_string(),
        node_id.to_string(),
        error.map(str::to_string),
    );
    let settled = database
        .write(move |connection| {
            connection.execute(
                "UPDATE errand SET \"done_at\" = ?3, \"error\" = ?4 \
                 WHERE \"id\" = ?1 AND \"node_id\" = ?2 AND \"done_at\" IS NULL",
                (id, node, now_ms(), error),
            )
        })
        .await?;
    Ok(settled > 0)
}

/// Every errand, newest first. For the page that will list them.
#[allow(dead_code)]
pub async fn all(database: &SqliteDatabase) -> NetworkResult<Vec<Record>> {
    Ok(database
        .read(|connection| {
            let mut statement = connection.prepare(
                "SELECT \"id\", \"node_id\", \"kind\", \"payload\", \"created_at\", \
                 \"taken_at\", \"done_at\", \"error\" FROM errand \
                 ORDER BY \"created_at\" DESC",
            )?;
            let records: wabot::sqlite::rusqlite::Result<Vec<Record>> =
                statement.query_map([], decode)?.collect();
            records
        })
        .await?)
}

#[allow(dead_code)]
pub async fn find(database: &SqliteDatabase, id: &str) -> NetworkResult<Option<Record>> {
    let id = id.to_string();
    Ok(database
        .read(move |connection| {
            connection
                .query_row(
                    "SELECT \"id\", \"node_id\", \"kind\", \"payload\", \"created_at\", \
                     \"taken_at\", \"done_at\", \"error\" FROM errand WHERE \"id\" = ?1",
                    [id],
                    decode,
                )
                .optional()
        })
        .await?)
}

fn decode(row: &Row<'_>) -> wabot::sqlite::rusqlite::Result<Record> {
    Ok(Record {
        id: row.get(0)?,
        node_id: row.get(1)?,
        kind: Kind::parse(&row.get::<_, String>(2)?),
        // A payload this version cannot parse reads as null rather than
        // failing the row: the page still has an errand to show, and
        // "something was asked and here is how it went" is more use
        // than an empty table.
        payload: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
        created_at: row.get(4)?,
        taken_at: row.get(5)?,
        done_at: row.get(6)?,
        error: row.get(7)?,
    })
}

#[cfg(test)]
mod tests {
    /// A service with no volume sends the payload it sent before the field
    /// existed: an owner that upgrades re-sends nothing and restarts no copy.
    #[test]
    fn a_host_without_volumes_says_what_it_said_before() {
        let before = serde_json::json!({
            "project": "lab",
            "service": "web",
            "image": "registry.example/web@sha256:abc",
            "registry": "registry.example",
            "env": {},
            "port": null,
            "slots": [1],
            "running": true,
        });
        let host: Host = serde_json::from_value(before.clone()).expect("an older payload");

        assert!(host.volumes.is_empty());
        assert_eq!(serde_json::to_value(&host).expect("payload"), before);
    }

    /// An instruction handed up to an authority is said again, because
    /// "delivered" is all this side ever learns.
    ///
    /// **The silent dead end this came out of.** A node that *collects*
    /// settles its errands over the wire with what happened, so a finished
    /// one really was carried out. An errand handed *up* is settled the
    /// moment the call returns 200 — the far side may then refuse it, and
    /// that never travels back. On the real network it did: refused for a
    /// grant that had never been written, marked delivered here, and never
    /// sent again through a restart and two deployments, because the
    /// instruction had not changed.
    #[tokio::test]
    async fn an_instruction_handed_to_an_authority_is_said_again() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::grant(&database, "nd-hub", "a-secret")
            .await
            .expect("this node takes orders from it");
        let payload = serde_json::json!({ "hostname": "shop.example", "upstreams": [] });

        let first = queue_if_changed(&database, "nd-hub", Kind::Edge, "edge:svc:shop", &payload)
            .await
            .expect("queued")
            .expect("the first time");
        // Handed over: the call returned 200 and that is all it means.
        settle(&database, "nd-hub", &first.id, None)
            .await
            .expect("delivered");

        assert!(
            queue_if_changed(&database, "nd-hub", Kind::Edge, "edge:svc:shop", &payload)
                .await
                .expect("again")
                .is_some(),
            "delivered is not done, and what the far side did never came back"
        );

        // A node that is *not* an authority settles with what happened, so
        // there a finished instruction is finished.
        let theirs = queue_if_changed(&database, "nd-leaf", Kind::Edge, "edge:svc:shop", &payload)
            .await
            .expect("queued")
            .expect("the first time");
        settle(&database, "nd-leaf", &theirs.id, None)
            .await
            .expect("carried out");
        assert!(
            queue_if_changed(&database, "nd-leaf", Kind::Edge, "edge:svc:shop", &payload)
                .await
                .expect("again")
                .is_none()
        );
    }

    /// An instruction that was refused is said again; one that worked is
    /// not.
    ///
    /// **Found on the real network.** An edge errand was refused because
    /// the grant it needed had never been written; the grant was fixed,
    /// and nothing was ever sent again — the payload was identical, so the
    /// comparison said "already told them". The operator would have had to
    /// change something irrelevant to force it.
    #[tokio::test]
    async fn a_refused_instruction_is_said_again_and_a_finished_one_is_not() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let payload = serde_json::json!({ "hostname": "shop.example", "upstreams": [] });

        let first = queue_if_changed(&database, "nd-far", Kind::Edge, "edge:svc:shop", &payload)
            .await
            .expect("queued")
            .expect("the first time is news");
        // Said twice while it is still pending: nothing, because it has
        // not been answered yet.
        assert!(
            queue_if_changed(&database, "nd-far", Kind::Edge, "edge:svc:shop", &payload)
                .await
                .expect("again")
                .is_none()
        );

        // Answered badly: the instruction did not happen, so saying it
        // again is not repetition.
        settle(&database, "nd-far", &first.id, Some("that node said no"))
            .await
            .expect("settled");
        let retried = queue_if_changed(&database, "nd-far", Kind::Edge, "edge:svc:shop", &payload)
            .await
            .expect("after a refusal")
            .expect("a refused instruction is sent again");

        // And answered well: quiet, whatever else happens.
        settle(&database, "nd-far", &retried.id, None)
            .await
            .expect("settled");
        assert!(
            queue_if_changed(&database, "nd-far", Kind::Edge, "edge:svc:shop", &payload)
                .await
                .expect("after it worked")
                .is_none()
        );
    }

    /// Two callers saying the same thing at once queue it once.
    ///
    /// **Shipped, and found by CI.** The comparison read the last
    /// instruction and the insert came after it, two statements apart, so a
    /// deployment's `tell_edges` and a form's both read "nothing said yet"
    /// and both queued — the same payload twice, a millisecond apart.
    /// `a_port_that_names_another_node_sends_it_an_errand` failed on CI the
    /// day `tell_edges` grew two reads and the window grew with it.
    #[tokio::test]
    async fn the_same_instruction_said_twice_at_once_is_queued_once() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let payload = serde_json::json!({ "hostname": "shop.example", "upstreams": [] });

        let (one, two) = tokio::join!(
            queue_if_changed(&database, "nd-far", Kind::Edge, "edge:svc:shop", &payload),
            queue_if_changed(&database, "nd-far", Kind::Edge, "edge:svc:shop", &payload),
        );

        let queued = [one.expect("one"), two.expect("two")]
            .into_iter()
            .flatten()
            .count();
        assert_eq!(queued, 1);
        assert_eq!(
            waiting(&database, "nd-far").await.expect("waiting").len(),
            1
        );
    }
    use super::*;

    async fn database() -> SqliteDatabase {
        crate::infra::db::open_in_memory().await.expect("open")
    }

    fn payload() -> serde_json::Value {
        serde_json::json!({ "service": "web", "image": "hub/proj/app@sha256:abc" })
    }

    #[tokio::test]
    async fn an_errand_waits_for_the_node_it_is_for() {
        let database = database().await;
        queue(&database, "nd-one", Kind::Host, &payload())
            .await
            .expect("queued");

        let collected = waiting(&database, "nd-one").await.expect("waiting");
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].kind, Kind::Host);
        assert_eq!(collected[0].payload, payload());

        assert!(
            waiting(&database, "nd-two")
                .await
                .expect("waiting")
                .is_empty(),
            "another node collected an errand that was not for it"
        );
    }

    /// Collecting is not what settles an errand. A node that fetched one
    /// and then died has to be given it again, and nothing here can tell
    /// that case from a slow one.
    #[tokio::test]
    async fn collecting_twice_hands_it_over_twice() {
        let database = database().await;
        let queued = queue(&database, "nd-one", Kind::Host, &payload())
            .await
            .expect("queued");

        for _ in 0..3 {
            let collected = waiting(&database, "nd-one").await.expect("waiting");
            assert_eq!(collected.len(), 1, "it stopped being handed over");
            assert_eq!(collected[0].id, queued.id);
        }

        // And collecting is recorded, so "asked for and never finished"
        // is distinguishable from "never asked for".
        let record = find(&database, &queued.id)
            .await
            .expect("query")
            .expect("there");
        assert!(record.taken_at.is_some());
        assert!(!record.done());
    }

    /// Both outcomes settle it. A failure is an answer; the state worth
    /// worrying about is one that never came back at all.
    #[tokio::test]
    async fn either_outcome_finishes_it() {
        let database = database().await;
        for (node, error) in [("nd-one", None), ("nd-two", Some("no such image"))] {
            let queued = queue(&database, node, Kind::Host, &payload())
                .await
                .expect("queued");
            assert!(settle(&database, node, &queued.id, error)
                .await
                .expect("settle"));

            let record = find(&database, &queued.id)
                .await
                .expect("query")
                .expect("there");
            assert!(record.done());
            assert_eq!(record.failed(), error.is_some());
            assert!(waiting(&database, node).await.expect("waiting").is_empty());
        }
    }

    /// One node must not settle another's errand by guessing an id, and
    /// an errand already finished must not be reopened by a late
    /// acknowledgement from a node that was retrying.
    #[tokio::test]
    async fn an_errand_is_settled_once_and_only_by_its_own_node() {
        let database = database().await;
        let queued = queue(&database, "nd-one", Kind::Host, &payload())
            .await
            .expect("queued");

        assert!(
            !settle(&database, "nd-two", &queued.id, None)
                .await
                .expect("settle"),
            "another node settled it"
        );
        assert!(settle(&database, "nd-one", &queued.id, None)
            .await
            .expect("settle"));
        assert!(
            !settle(&database, "nd-one", &queued.id, Some("actually it failed"))
                .await
                .expect("settle"),
            "a finished errand was reopened"
        );

        let record = find(&database, &queued.id)
            .await
            .expect("query")
            .expect("there");
        assert!(!record.failed(), "the late failure overwrote the outcome");
    }

    /// A database's certificate is admitted by the grant that admitted the
    /// database. Asking for `edge` would refuse it on a node that keeps data
    /// and answers for no names — which is what a private node holding a
    /// primary is — and the primary would present a certificate the owner's
    /// page never showed.
    #[test]
    fn a_database_certificate_needs_store_and_an_edge_one_still_needs_edge() {
        use crate::domain::values::capability::Capability;
        let certificate = |database: bool| {
            serde_json::to_value(Certificate {
                name: "db.shop.example".into(),
                cert_pem: "c".into(),
                key_pem: "k".into(),
                database,
            })
            .expect("encodes")
        };
        assert_eq!(
            consent_for(Kind::Certificate, &certificate(true)),
            Some(Capability::Store)
        );
        assert_eq!(
            consent_for(Kind::Certificate, &certificate(false)),
            Some(Capability::Edge)
        );
        assert!(
            certificate(false).get("database").is_none(),
            "an edge's instruction reads the same to a node that predates the field"
        );
    }

    /// A store is somebody's data, as a database is, and a node that agreed
    /// only to run containers is not keeping it. An older node reads the
    /// kind as unknown and refuses it with a sentence about versions.
    #[test]
    fn a_store_needs_store_and_reads_as_unknown_where_stores_are_not_known() {
        use crate::domain::values::capability::Capability;
        assert_eq!(
            consent_for(Kind::Store, &serde_json::Value::Null),
            Some(Capability::Store)
        );
        assert_eq!(Kind::parse("store"), Kind::Store);
        assert_eq!(Kind::Store.as_str(), "store");
        assert!(!holds_stores(Some("0.37.0")));
        assert!(!holds_stores(None));
        assert!(holds_stores(Some(STORES_SINCE)));
    }

    /// The node reading an errand is running a different version than
    /// the node that wrote it as often as not. An instruction from the
    /// future has to be something the code can hold and refuse.
    #[test]
    fn an_instruction_this_version_does_not_know_is_a_value_not_a_crash() {
        assert_eq!(Kind::parse("host"), Kind::Host);
        assert_eq!(Kind::parse("edge"), Kind::Edge);
        assert_eq!(Kind::parse("certificate"), Kind::Certificate);
        assert_eq!(Kind::Certificate.as_str(), "certificate");
        // Something a later version might add. This example used to be
        // `edge`, which is the point: today's unknown is tomorrow's
        // kind, and what has to keep working is the *shape* of not
        // knowing.
        assert_eq!(Kind::parse("backup"), Kind::Unknown);
        assert_eq!(Kind::parse(""), Kind::Unknown);

        // And over the wire, which is where it actually arrives.
        let from_the_future: Errand =
            serde_json::from_str(r#"{"id":"er-1","kind":"backup","payload":{}}"#).expect("decodes");
        assert_eq!(from_the_future.kind, Kind::Unknown);
    }

    #[tokio::test]
    async fn the_list_says_what_became_of_each_one() {
        let database = database().await;
        let first = queue(&database, "nd-one", Kind::Host, &payload())
            .await
            .expect("queued");
        queue(&database, "nd-one", Kind::Host, &payload())
            .await
            .expect("queued");
        settle(&database, "nd-one", &first.id, Some("refused"))
            .await
            .expect("settle");

        let all = all(&database).await.expect("list");
        assert_eq!(all.len(), 2);
        assert_eq!(all.iter().filter(|r| r.done()).count(), 1);
        assert_eq!(all.iter().filter(|r| r.failed()).count(), 1);
    }
}
