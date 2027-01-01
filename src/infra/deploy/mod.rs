//! From a row to a running container, and back.
//!
//! Everything above this module records *intent* — a service exists,
//! it should be running. Everything below it reports *fact* —
//! containerd has a task, or it does not. This is the only place the
//! two meet, and the only place allowed to disagree with either.
//!
//! ## Observed, not remembered
//!
//! The badge on a page comes from asking containerd, not from a column
//! somebody wrote when they pressed a button. A node that reports what
//! it was told is a node that lies after the first crash.
//!
//! ## Reconciling is the same code as deploying
//!
//! Boot does not have its own path: it asks, for each service that
//! should be running, whether it is — and deploys the ones that are
//! not. So the recovery after a reboot is the operation that was
//! tested by every deployment before it.

pub mod ceilings;
pub mod connections;
pub mod database;
mod directory;
pub mod dns;
pub mod edge_withdrawals;
pub mod egress;
pub mod forwards;
pub mod hold;
pub mod hosts;
pub mod instruction;
pub mod jobs;
pub mod logs;
mod measure;
pub mod names;
pub mod planner;
pub mod publish;
pub mod quotas;
pub mod restarts;
pub mod routing;
pub mod standbys;
pub mod store;
pub mod stores;
pub mod surplus;
pub mod upstreams;
pub mod users;

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::database::Engine;
use crate::domain::entities::port::Port;
use crate::domain::entities::project::Project;
use crate::domain::entities::release::Release;
use crate::domain::entities::replica::Replica;
use crate::domain::policies::{mysql, postgres, valkey};
use crate::infra::network::errand;
use crate::infra::repositories::databases;
use crate::infra::repositories::ports;
use crate::infra::repositories::releases;
use crate::infra::repositories::replicas;

use crate::domain::entities::service::{DesiredState, Kind, Service};
use crate::domain::errors::PlatformError;
use crate::infra::repositories::services;
use crate::infra::repositories::volumes;
use crate::infra::runtime::client::Containerd;
use crate::infra::runtime::containers::{self, TaskStatus};
use crate::infra::runtime::network::{self, PortMapping, ProjectNetwork};
use crate::infra::runtime::spec::{BindMount, ContainerRequest};

#[derive(Debug, thiserror::Error)]
pub enum DeployError {
    #[error("containerd: {0}")]
    Runtime(#[from] crate::infra::runtime::client::ClientError),
    #[error("network: {0}")]
    Network(#[from] network::NetworkError),
    /// The overlay's, not the bridge's. Reading which node holds a
    /// copy of a database is a question about the network of nodes.
    #[error("{0}")]
    Nodes(#[from] crate::infra::network::NetworkError),
    #[error(transparent)]
    Platform(#[from] PlatformError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The image could not be fetched, and nothing was touched yet: a copy
    /// that was running still is.
    #[error("the image could not be fetched: {0}")]
    NotFetched(String),
    /// Something the caller asked for that this node will not do — a
    /// service with nothing placed here, and nothing to deploy.
    #[error("{0}")]
    Refused(String),
}

pub type DeployResult<T> = Result<T, DeployError>;

/// What a service is actually doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observed {
    /// A task exists and containerd says it is running.
    Running { pid: u32, address: Option<String> },
    /// A container exists, but its task is not running — it exited, or
    /// it never started.
    Stopped { exit_code: u32 },
    /// containerd has never heard of it.
    Absent,
    /// containerd could not be asked. Distinct from `Absent` on
    /// purpose: "the runtime is down" and "this service is not
    /// deployed" are different problems with different fixes, and
    /// collapsing them sends somebody to redeploy a healthy service.
    Unknown(String),
}

/// The node's deploy path.
///
/// Holds no containerd connection: it opens one per operation. A
/// deployment is seconds of work against a socket that may have been
/// restarted since the last one, and a cached channel that has to be
/// revalidated is more machinery than reconnecting.
/// One copy of a service this node claims.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub container: String,
    /// The service it is a copy of, which is what an archive is named
    /// after.
    pub service: String,
    /// A managed engine copies its own volume with its own tool, and a
    /// plain service's is a file copy. The distinction belongs here
    /// rather than at each caller because it is read off the same row.
    pub managed: bool,
}

impl Claim {
    /// Just the container ids, for the callers that only ask "is this
    /// claimed".
    pub fn containers(claims: &[Claim]) -> Vec<String> {
        claims.iter().map(|claim| claim.container.clone()).collect()
    }
}

#[derive(Clone)]
pub struct Deployer {
    database: Arc<SqliteDatabase>,
    /// Written once at startup and bind-mounted into every container.
    resolv_conf: PathBuf,
    /// The whole config, because the node's domain can change while it
    /// runs and is read per use rather than captured here.
    config: crate::infra::config::Config,
    /// The live table the listener reads, when there is one. `None` in
    /// a test and in `install`, where nothing is serving.
    routes: Option<Arc<crate::infra::edge::routes::RouteTable>>,
    /// How to tell the certificate loop that a hostname appeared.
    certificates: Option<Arc<crate::infra::edge::acme::Wake>>,
    /// Where this node's own deployments are queued. `None` where nothing
    /// runs jobs, and then a change of placement queues none.
    jobs: Option<wabot::prelude::Container>,
}

/// What an instruction to a node holding copies says about the placement.
///
/// Two instructions, not a flag: `slots: []` means "this service is not
/// yours to run any more" — the far node stops what it holds and deletes
/// its own rows — which is exactly right for a deletion and data loss for
/// a stop. Naming them keeps the empty vector from being something a
/// caller passes by accident.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holding {
    /// What that node holds, and whether the service is meant to run.
    AsPlaced,
    /// Nothing.
    LetGo,
}

/// What a node has of one resource, and what is already spoken for.
#[derive(Debug, Clone, Copy)]
pub struct Room {
    /// What may be promised: the machine, less what the node keeps.
    pub allocatable: u64,
    /// Whether the machine's size could be read at all.
    pub known: bool,
    /// The sum of every ceiling on every copy here, this one included.
    pub committed: u64,
    /// What this service's own copies add to `committed`, in total: nothing
    /// for a service that is stopped or has no copy there.
    ///
    /// It was a ceiling per copy, multiplied by however many copies the
    /// caller was asking about. So placing a new copy took back a ceiling
    /// the node had never counted, and a node told to go from one copy to
    /// two took back two — both admitted one ceiling more than there was.
    pub held: u64,
}

/// Whether one more promise this size can be kept, and why not.
///
/// Pure, and separate from the readings, because this is the part
/// somebody would argue with — and because a test for it should not
/// need a machine with a particular amount of memory. The first version
/// was not, and it refused *everything* on any machine whose total it
/// could not read: `room_for` ran on a laptop with no `/proc/meminfo`,
/// `allocatable` came out nought, and a node that cannot measure itself
/// became a node that will not let you set a limit.
///
/// **What is not known is not enforced.** A reserve you cannot measure
/// is not one you can hold back, and refusing on the strength of a
/// reading that failed is a rule made of a missing number.
///
/// `held` is subtracted before the sum, or a ceiling would be refused
/// by its own current value — a form that lets somebody set a number
/// once and never change their mind, which is worse than no check
/// because it looks like a rule.
///
/// **A promise that does not grow is never refused.** On a node promised
/// past what it has, the sum after lowering a ceiling still did not fit,
/// so the one form the node's page asked somebody to use refused them —
/// the same rule the errand learned: consent is for taking work on.
///
/// `copies` is how many this service holds there afterwards.
///
/// `who` names the machine the numbers belong to. It used to say "this
/// node" and mean it, because there was nowhere else to ask; the moment
/// a row can answer for another machine that sentence is a lie, and the
/// wrong one — somebody reads a refusal naming their own console and
/// goes looking at the wrong meters.
pub fn fits(
    room: Room,
    wanted: u64,
    copies: u64,
    who: &str,
    say: impl Fn(u64) -> String,
) -> Option<String> {
    if !room.known {
        return None;
    }
    let asked = wanted.saturating_mul(copies);
    if asked <= room.held {
        return None;
    }
    let others = room.committed.saturating_sub(room.held);
    let after = others.saturating_add(asked);
    if after <= room.allocatable {
        return None;
    }
    Some(format!(
        "{who} has {} to promise and {} is already promised; {} × {copies} does not fit",
        say(room.allocatable),
        say(others),
        say(wanted),
    ))
}

/// What a machine has of both resources, ready for [`fits`].
///
/// The pair rather than one at a time, because a placement asks about
/// both and the answer that matters is the first refusal.
#[derive(Debug, Clone, Copy)]
pub struct Rooms {
    pub memory: Room,
    pub cpu: Room,
}

impl Rooms {
    /// The two ceilings of **another** machine, from what it reported.
    ///
    /// `None` when that node has not said — which is not the same as a
    /// node with nothing left, and the difference is the whole point.
    /// [`fits`] declines to enforce a rule made of a missing number; a
    /// selector declines to *choose* a machine it knows nothing about.
    /// Two different answers to one absence, and collapsing them would
    /// either refuse everything or place blind.
    ///
    /// Pure, like `fits` and for the same reason: the arithmetic
    /// somebody would argue with should be testable without a machine of
    /// a particular size, and now without a second machine at all.
    ///
    /// `held` is what this service's copies there add to what it
    /// reported, so they come back out before the comparison, exactly as
    /// they do locally.
    pub fn reported(capacity: &crate::infra::network::Capacity, held: Committed) -> Self {
        Self {
            memory: Room {
                allocatable: capacity.memory_allocatable,
                // Reporting it at all is the knowing. A node that could
                // not read its own meters sends nothing rather than
                // zeroes — see `collect::capacity`.
                known: true,
                committed: capacity.memory_committed,
                held: held.memory,
            },
            cpu: Room {
                allocatable: u64::from(capacity.cpu_allocatable),
                known: true,
                committed: u64::from(capacity.cpu_committed),
                held: u64::from(held.cpu),
            },
        }
    }

    /// Whether a machine can keep one more copy this size, and why not.
    ///
    /// Memory only. A machine's CPU may be promised beyond what it has —
    /// decided by Jorge on 2026-11-18 — because a container over its share
    /// is throttled rather than killed, and the guard's `cpu.max` keeps the
    /// node's reserve whatever was promised.
    pub fn admits(&self, memory: Option<u64>, copies: u64, who: &str) -> Option<String> {
        fits(
            self.memory,
            memory?,
            copies,
            who,
            crate::infra::node::memory::human,
        )
    }
}

/// [`fits`] for millicores, which an organisation's quota still refuses
/// with though a machine no longer does.
pub fn fits_cpu(room: Room, millicores: u32, copies: u64, who: &str) -> Option<String> {
    fits(room, u64::from(millicores), copies, who, |millicores| {
        crate::domain::policies::presets::cpu_label(u32::try_from(millicores).unwrap_or(u32::MAX))
    })
}

/// What a drain moved, and what it could not.
///
/// **Both halves, always.** A drain that reported only its successes
/// would read as finished while a database primary and two services with
/// nowhere to go sat exactly where they were — and the operator would
/// find out by shutting the machine down. Each refusal is a sentence
/// naming the copy and why, because that is what somebody acts on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Drained {
    /// Rows pointed somewhere else here. **Not containers stopped
    /// there**: the far node stops when it next collects, which for a
    /// machine that is down is whenever it comes back.
    pub moved: usize,
    pub refused: Vec<String>,
}

/// What this node has promised to the copies it runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Committed {
    /// Bytes, summed over every copy here with a ceiling.
    pub memory: u64,
    /// Millicores, likewise.
    pub cpu: u32,
    /// How many copies have no memory ceiling at all.
    ///
    /// Reported rather than folded in, because there is no honest number
    /// to fold: a container with no limit may take everything, and a sum
    /// that silently omitted them would be a figure an operator trusts
    /// for a decision it cannot support.
    pub unbounded: usize,
}

/// A verdict a test asserts cannot hang on the machine running it: the
/// 512 MB VM refused what a laptop, which cannot read its own meters,
/// admitted, and the same suite failed in one place and passed in the
/// other.
pub fn measured_total() -> u64 {
    match cfg!(test) {
        true => 0,
        false => crate::infra::node::memory::total(),
    }
}

/// The lock that makes two deployments of one service take turns.
///
/// A process-wide singleton rather than a field, because two `Deployer`
/// values in one process must share it — a lock each would be no lock at
/// all, and `Deployer::new` is called in more than one place.
/// What a backup took of one database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackedUp {
    ByItsTool(u64),
    /// Its primary's files as they lay, with nothing running on them.
    AtRest(u64),
    /// Here, and it has never held a database.
    NothingYet,
    Elsewhere,
}

enum Taking<'a> {
    Asking(&'a Replica),
    AtRest(&'a Replica),
    Elsewhere,
}

/// A standby first, the primary second, of the copies here that answer:
/// a base backup is a full read, and a standby is where that costs the
/// writes nothing. With none answering, the primary's files when it is
/// here — and never a standby's, which hold what it had replayed when it
/// stopped. A primary on another node is that node's to back up.
fn taking(placements: &[Replica], primary_slot: u32) -> Taking<'_> {
    let here = || {
        placements
            .iter()
            .filter(|replica| replica.is_here() && !replica.evicted())
    };
    let answering = here()
        .filter(|replica| replica.address.is_some())
        .min_by_key(|replica| (replica.slot == primary_slot, replica.slot));
    match (
        answering,
        here().find(|replica| replica.slot == primary_slot),
    ) {
        (Some(replica), _) => Taking::Asking(replica),
        (None, Some(primary)) => Taking::AtRest(primary),
        (None, None) => Taking::Elsewhere,
    }
}

enum Rest {
    Resting,
    Running,
    Unknown(String),
}

/// A task containerd still holds that is not stopped — created, paused —
/// is not at rest.
async fn rest_of(client: &Containerd, container: &str) -> Rest {
    match containers::status(client, container).await {
        Ok(None) => Rest::Resting,
        Ok(Some(task)) if task.status == "STOPPED" => Rest::Resting,
        Ok(Some(_)) => Rest::Running,
        Err(error) => Rest::Unknown(error.to_string()),
    }
}

fn deploy_lock() -> &'static wabot::async_jobs::InProcessLocker {
    static LOCK: std::sync::OnceLock<wabot::async_jobs::InProcessLocker> =
        std::sync::OnceLock::new();
    LOCK.get_or_init(wabot::async_jobs::InProcessLocker::new)
}

/// A service's lock, held from its teardown until its rows are gone.
#[must_use = "held until the service's rows are deleted"]
pub struct TornDown {
    _held: Box<dyn Send>,
}

/// Where a container's published ports are written, so that something
/// other than the deployment can ask what they were.
const PORTS_LABEL: &str = "wabot.ports";

/// And whether it was started archiving its write-ahead log.
///
/// The same idea as the ports, for the same reason: `archive_mode` is a
/// postmaster setting written into the arguments, so it changes only at
/// a deployment — and nothing would cause one. Turning the switch on
/// left a page saying "on" over a database that was not archiving, which
/// is worse than a switch that does nothing.
const ARCHIVING_LABEL: &str = "wabot.archiving";

impl Deployer {
    pub fn new(database: Arc<SqliteDatabase>, config: &crate::infra::config::Config) -> Self {
        Self {
            database,
            resolv_conf: config.node.data_dir.join("resolv.conf"),
            config: config.clone(),
            routes: None,
            certificates: None,
            jobs: None,
        }
    }

    pub fn with_jobs(mut self, container: wabot::prelude::Container) -> Self {
        self.jobs = Some(container);
        self
    }

    /// What this node is configured with — the data directory, mainly, for
    /// a caller that has the deployer and no config of its own.
    pub fn config(&self) -> &crate::infra::config::Config {
        &self.config
    }

    /// Hand the deployer the table the edge is serving from, so a
    /// deployment takes effect without a restart.
    pub fn with_routes(mut self, routes: Arc<crate::infra::edge::routes::RouteTable>) -> Self {
        self.routes = Some(routes);
        self
    }

    /// The live table the listener reads, when there is one.
    pub fn routes(&self) -> Option<&Arc<crate::infra::edge::routes::RouteTable>> {
        self.routes.as_ref()
    }

    /// Hand the deployer the certificate loop's doorbell, so a service
    /// given a hostname does not wait out the renewal interval for a
    /// certificate nobody asked for on its behalf.
    pub fn with_certificates(mut self, wake: Arc<crate::infra::edge::acme::Wake>) -> Self {
        self.certificates = Some(wake);
        self
    }

    /// Recompute the routes. Called after anything that can change
    /// where a hostname points.
    pub async fn sync_routes(&self) {
        if let Err(error) = routing::sync(
            &self.database,
            crate::infra::node::settings::domain(&self.database)
                .await
                .as_deref(),
            self.routes.as_ref(),
        )
        .await
        {
            tracing::error!(%error, "could not update the routes");
        }

        // The doors the kernel guards change with the same things: a list
        // saved, a port published, a service gone.
        crate::infra::firewall::converge(&self.database).await;

        // The routes and the certificates answer for the same names, so
        // whatever changed one has to let the other look again.
        if let Some(wake) = &self.certificates {
            wake.now();
        }

        // And the other nodes, about the names this one stopped asking
        // them to answer for — whatever it was that dropped them.
        edge_withdrawals::withdraw_unwanted(&self.database).await;

        // And the names *inside* the containers, which answer the same
        // question one layer down. Here rather than in the deploy path
        // because every caller of this is something that moved a
        // container, and a container that moved is a name that points
        // somewhere else.
        self.sync_hosts().await;
    }

    /// The doors put back as the rows say: the kernel's rules written
    /// again if something took them away, and the edge's lists reloaded
    /// when they changed under it — which is how `wabot-deploy allowlist`,
    /// run as another process, reaches this one.
    pub async fn converge_doors(&self, seen: &mut Option<String>) {
        crate::infra::firewall::heal(&self.database).await;
        self.keep_projects_apart(true).await;
        if self.routes.is_none() {
            return;
        }
        let Ok(lists) = crate::infra::repositories::allowlists::all(&self.database).await else {
            return;
        };
        let mut lists: Vec<_> = lists.into_iter().collect();
        lists.sort();
        let now = format!("{lists:?}");
        // The routes again and not only the table: a route for a name of
        // this node's own carries its list, as one sent elsewhere does.
        if seen.as_ref().is_some_and(|before| *before != now) {
            self.sync_routes().await;
        }
        *seen = Some(now);
    }

    /// The kernel told which networks may reach which, from the rows.
    ///
    /// `healing` writes it whatever the last pass wrote. Before a
    /// container starts, so a project's first container is never on a
    /// bridge the rules do not know yet, and a standby never dials a
    /// primary they have not let it reach.
    pub async fn keep_projects_apart(&self, healing: bool) {
        let plan = match self.isolation_plan().await {
            Ok(plan) => plan,
            Err(error) => {
                tracing::warn!(%error, "could not read which networks this node keeps apart");
                return;
            }
        };
        match healing {
            true => crate::infra::isolation::heal(&self.database, &plan).await,
            false => crate::infra::isolation::converge(&self.database, &plan).await,
        }
    }

    pub(crate) async fn isolation_plan(&self) -> DeployResult<crate::infra::isolation::Plan> {
        let bridges = crate::infra::repositories::projects::network_indexes(&self.database).await?;
        let nodes = crate::infra::network::all(&self.database).await?;
        let mut followed = Vec::new();
        for project in crate::infra::repositories::projects::all(&self.database).await? {
            let Some(index) =
                crate::infra::repositories::projects::network_index(&self.database, &project.id)
                    .await?
            else {
                continue;
            };
            let net = ProjectNetwork::new(index)?;
            for service in services::all(&self.database, Some(&project.id)).await? {
                if !service.kind.is_database() {
                    continue;
                }
                let Some(row) = databases::of_service(&self.database, &service.id).await? else {
                    continue;
                };
                let placements = replicas::of_service(&self.database, &service.id).await?;
                let follows_here = placements.iter().any(|replica| {
                    replica.is_here()
                        && !replica.evicted()
                        && row.role_of(replica.slot) == postgres::Role::Standby
                });
                if !follows_here {
                    continue;
                }
                let Ok(Some((host, port))) = self.primary_endpoint(&row, &placements, &nodes, &net)
                else {
                    continue;
                };
                match host.parse::<Ipv4Addr>() {
                    Ok(address) if !net.holds(address) => {
                        followed.push(crate::infra::isolation::Followed {
                            index,
                            address,
                            port,
                        })
                    }
                    _ => {}
                }
            }
        }
        followed.sort();
        followed.dedup();
        let now = crate::infra::clock::now_ms();
        let me = self.overlay_ip().await;
        let mut egress = Vec::new();
        for enforced in crate::infra::repositories::egress::by_network(&self.database).await? {
            let learned = match enforced.destinations.is_anywhere() {
                true => Vec::new(),
                false => {
                    crate::infra::repositories::egress::learned(
                        &self.database,
                        &enforced.project_id,
                        now,
                    )
                    .await?
                }
            };
            let elsewhere =
                !enforced.exits.is_empty() && !me.is_some_and(|me| enforced.exits.contains(&me));
            egress.push(crate::infra::isolation::Egress {
                index: enforced.index,
                destinations: enforced.destinations,
                learned,
                elsewhere,
            });
        }
        Ok(crate::infra::isolation::Plan {
            api_port: self.config.edge.https_port,
            bridges,
            followed,
            egress,
        })
    }

    /// Rewrite every local container's `/etc/hosts` from the rows.
    ///
    /// Every one of them, not only the service that changed: a
    /// deployment changes what its *neighbours* can reach, and a file
    /// that only the moved container had rewritten would leave the rest
    /// of the project pointing at where it used to be.
    ///
    /// In place, so a running container sees it at once — see
    /// `deploy::hosts`. That is the whole reason this is worth doing on
    /// every change rather than only at start.
    pub(crate) async fn sync_hosts(&self) {
        if let Err(error) = self.write_hosts().await {
            tracing::error!(%error, "could not update the names inside containers");
        }
    }

    /// The slot whose copy takes a database's name, and the qualified name
    /// the containers beside a service resolve it by.
    pub(crate) async fn names_of(
        &self,
        project: &Project,
        service: &Service,
        domain: Option<&str>,
    ) -> DeployResult<(Option<u32>, Option<String>)> {
        let row = match service.kind.is_database() {
            true => databases::of_service(&self.database, &service.id).await?,
            false => None,
        };
        // The owner's domain, when this is somebody's copy. A qualified name
        // built from *this* machine's domain is one no client would write —
        // the database is not this node's and neither is its name.
        let suffix = row
            .as_ref()
            .and_then(|r| r.owner_domain.clone())
            .or_else(|| domain.map(str::to_string));
        let qualified = match row.is_some() {
            // The name itself, not the domain to build one from: a
            // database's is the operator's to choose and may sit under a
            // domain that has nothing to do with this node's.
            true => {
                crate::infra::deploy::database::qualified_name(
                    &self.database,
                    service,
                    &project.slug,
                    suffix.as_deref(),
                )
                .await?
            }
            // An ordinary service keeps the derived name it has always had
            // in here. Its own hostname is what an edge serves, which is a
            // different question from what the containers beside it resolve.
            false => suffix
                .as_ref()
                .map(|domain| format!("{}.{}.{domain}", service.slug, project.slug)),
        };
        Ok((row.as_ref().map(|r| r.primary_slot), qualified))
    }

    async fn write_hosts(&self) -> DeployResult<()> {
        let domain = crate::infra::node::settings::domain(&self.database).await;
        let data_dir = &self.config.node.data_dir;

        for project in crate::infra::repositories::projects::all(&self.database).await? {
            let services = services::all(&self.database, Some(&project.id)).await?;
            // **Per project, not once for the node.** An organisation's
            // names hang off its own domain, so the suffix is a property
            // of whose project this is rather than of the machine — and
            // the copy on another node has to resolve the same name this
            // one does.
            let domain = crate::infra::repositories::project_domain::domain_for(
                &self.database,
                &project,
                domain.as_deref(),
            )
            .await;

            // What each copy answers on. The reserved address when there
            // is one — a database's, which does not move — and otherwise
            // where it was last seen.
            let index = crate::infra::repositories::projects::ensure_network_index(
                &self.database,
                &project.id,
            )
            .await?;
            let net = ProjectNetwork::new(index)?;
            let mut addresses = std::collections::BTreeMap::new();
            let mut named = Vec::new();

            for service in &services {
                let (primary_slot, qualified) =
                    self.names_of(&project, service, domain.as_deref()).await?;
                named.push((service.slug.clone(), primary_slot, qualified));

                for replica in replicas::of_service(&self.database, &service.id).await? {
                    if !replica.is_here() || replica.evicted() {
                        continue;
                    }
                    let address = match replica.reserved_host {
                        Some(host) => Some(net.reserved_address(host)?.to_string()),
                        None => replica.address.clone(),
                    };
                    if let Some(address) = address {
                        addresses.insert((service.slug.clone(), replica.slot), address);
                    }
                }
            }

            let here = addresses.keys().cloned().collect();
            match self.stood_in(&project, &here).await {
                Ok(stood) => {
                    for listed in stood.services {
                        if !named.iter().any(|(slug, _, _)| *slug == listed.0) {
                            named.push(listed);
                        }
                    }
                    addresses.extend(stood.addresses);
                }
                Err(error) => tracing::warn!(project = %project.slug, %error,
                    "names that run only on other nodes are missing from this project's hosts files"),
            }

            for service in &services {
                for replica in replicas::of_service(&self.database, &service.id).await? {
                    if !replica.is_here() || replica.evicted() {
                        continue;
                    }
                    let id = replica.container_id(&project.slug, &service.slug);
                    // Per reader, because the read pool is ordered for
                    // whoever is going to read it.
                    let entries = hosts::entries_for(&named, &addresses, &project.slug, &id);
                    hosts::write(data_dir, &id, &entries)?;
                    // Rewritten beside the names, and only where a deployment
                    // already placed one: who signs what a name answers with
                    // changes when the names do, and a running container
                    // reads the file at its next connection.
                    let authorities = database::config_dir(data_dir, &id).join("ca.crt");
                    if authorities.exists() {
                        if let Ok(pem) = self.authorities_for(service).await {
                            if std::fs::read_to_string(&authorities).ok() != Some(pem.clone()) {
                                std::fs::write(&authorities, pem)?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The authorities a container here verifies with: this node's, and
    /// that of the node that placed it, when another did.
    ///
    /// That node's databases present that node's certificates wherever
    /// their primary runs — its page shows them, and a client outside is
    /// handed its authority to verify them — and a service it placed here
    /// is the only kind that reaches one of them by name, being in the same
    /// project.
    async fn authorities_for(
        &self,
        service: &Service,
    ) -> Result<String, crate::infra::edge::certs::CertError> {
        let mut pem = crate::infra::edge::certs::ca_certificate_pem(&self.database).await?;
        let theirs = match &service.origin_node_id {
            Some(origin) => crate::infra::network::find(&self.database, origin)
                .await
                .ok()
                .flatten()
                .and_then(|node| node.ca_pem),
            None => None,
        };
        if let Some(theirs) = theirs.filter(|theirs| !pem.contains(theirs.trim())) {
            if !pem.ends_with('\n') {
                pem.push('\n');
            }
            pem.push_str(&theirs);
        }
        Ok(pem)
    }

    /// Start (or restart) every copy of a service that runs here.
    ///
    /// The service is what to run; a replica is one running copy of it.
    /// Returns the address of the first one, which is what a caller
    /// that used to get "the" address wants — and what routing used to
    /// read before it learned to gather them.
    ///
    /// `None` when no copy of it runs **here**, which is a service placed
    /// entirely on other nodes. That used to be a refusal — "has no
    /// replica on this node" — and it was wrong in the way a page shows:
    /// the service exists, it runs, and the one thing its owner could not
    /// do was start it again after stopping it, because the only door
    /// refused before reaching the nodes that hold it. `None` too when the
    /// service was stopped after `asked_at`, which is when somebody asked
    /// for this deployment.
    pub async fn deploy(
        &self,
        project: &Project,
        service: &Service,
        asked_at: Option<i64>,
    ) -> DeployResult<Option<Ipv4Addr>> {
        // **One deployment of a service at a time.**
        //
        // `containers::run` removes the container and its snapshot before
        // it creates them, which is right against *one* deployment and
        // says nothing about two: the second reaches
        // `Snapshots.Prepare` between the first's remove and its create,
        // and containerd answers `snapshot "…": already exists`.
        //
        // **Measured on the nodes**, 2026-08-25, and the log tells the
        // whole story in three lines — one deploy succeeded, the next
        // failed on the snapshot, a third succeeded. The copy ran the
        // whole time; what it cost was a red error on the page for the
        // loser of a race, cleared by the next report. Two deployments
        // were in flight because a release that added fields to
        // `errand::Host` made every payload differ once, so an errand
        // arrived while somebody was pressing the button.
        //
        // The lock is here rather than at the three call sites for the
        // reason this codebase keeps rediscovering: a rule spelled out
        // per caller is one the next caller forgets. In-process is
        // enough — a node is one binary, and two nodes deploying "the
        // same" service are deploying two different containers.
        //
        // Keyed by service and not by node: two services deploying at
        // once is the ordinary case and must stay concurrent.
        let _held = {
            use wabot::async_jobs::Locker;
            deploy_lock().acquire(&service.id).await
        };

        // Asked under the lock: a deployment queued behind another is still
        // waiting here when the stop arrives. And asked of the moment, not of
        // the state, because a stopped service is what Deploy starts.
        let stopped_since_asked = match asked_at {
            Some(asked_at) => {
                services::stopped_since(&self.database, &service.id, asked_at).await?
            }
            None => false,
        };
        if stopped_since_asked {
            tracing::info!(
                service = %service.slug,
                "stopped after this deployment was asked for; not deployed"
            );
            return Ok(None);
        }

        // Before every branch below, because each of them sets the service
        // running — the one with no image and the one with no copy here as
        // much as the one that starts containers.
        if let Some(refusal) = self.room_to_start(project, service).await {
            services::set_last_error(&self.database, &service.id, Some(&refusal)).await?;
            return Err(DeployError::Refused(refusal));
        }
        services::set_last_error(&self.database, &service.id, None).await?;

        // **Nothing to run yet.** A service created without an image is
        // waiting for the first push to its own repository, and there is
        // no reference to pull. Said on the row rather than attempted:
        // containerd's answer to an empty reference is not a sentence
        // anybody can act on, and this is a state somebody chose rather
        // than a failure.
        if service.awaiting_push() {
            services::set_desired_state(&self.database, &service.id, DesiredState::Running).await?;
            services::set_last_error(
                &self.database,
                &service.id,
                Some(
                    "no image yet — push one to this service's repository, or set one in settings",
                ),
            )
            .await?;
            tracing::info!(
                service = %service.slug,
                "nothing to deploy: this service has no image yet"
            );
            return Ok(None);
        }

        // **A deployment nobody chose a release for runs the current one,
        // never what the tag says now.** The tag moves with every push,
        // including one nobody deployed, and a restart reads the release:
        // so a deploy by tag ran one image and the next boot brought back
        // another. Worse on a node holding a copy: it was told the tag, and
        // `images::ensure` pulls nothing for a name it already has, so it
        // ran whatever it had first pulled under it. node-0 told node-l1
        // `nubo-testing:latest` on every start, and the copy came up older
        // than the release node-0 was on (Jorge, 2026-11-16).
        let released = self.released(service).await;
        // What the copies here are started from, which is what every other
        // node holding one is told.
        let said = self.instruction_here(project, &released).await?;
        let wanted = match &said {
            Some(said) => said.service(&released),
            None => released,
        };
        let service = &wanted;

        let mine = self.mine(service).await?;
        let Some(first) = mine.first().cloned() else {
            services::set_desired_state(&self.database, &service.id, DesiredState::Running).await?;
            self.tell_holders(project, service, Holding::AsPlaced).await;
            self.dispatch_standbys(service).await;
            tracing::info!(
                service = %service.slug,
                "no copy here: the nodes holding this service were told to run it"
            );
            return Ok(None);
        };

        // The intent is the service's, not one copy's: `stopped` has to
        // mean the whole service, or a reconcile would start back the
        // replicas somebody did not stop.
        services::set_desired_state(&self.database, &service.id, DesiredState::Running).await?;

        let mut first_address = None;
        let mut failure = None;
        let mut stopped = false;
        let mut left = false;
        let mut up: Vec<String> = Vec::new();
        for replica in &mine {
            // A copy that already runs what was said is left as it is,
            // which is what lets an instruction be said twice. Starting it
            // again is something the instruction says: `afresh_since`.
            if said.is_some() && self.runs_what_was_said(project, service, replica).await {
                left = true;
                up.push(replica.id.clone());
                if replica.id == first.id {
                    first_address = replica
                        .address
                        .as_deref()
                        .and_then(|address| address.parse().ok());
                }
                continue;
            }
            match self
                .deploy_one(project, service, replica, said.as_ref())
                .await
            {
                Ok(Some(address)) => {
                    up.push(replica.id.clone());
                    if replica.id == first.id {
                        first_address = Some(address);
                    }
                }
                Ok(None) => stopped = true,
                Err(error) => failure = Some(error),
            }
        }

        // The routes go up once, after all of them: rebuilding per
        // replica would publish a half-deployed service n times.
        self.sync_routes().await;

        // And the nodes holding standbys are told where the primary
        // answers — *after* it deployed, which is when its overlay port
        // exists. An errand written when somebody clicked would have
        // carried an address that had not been assigned yet, which is
        // the whole reason this is recomputed rather than emitted.
        self.dispatch_standbys(service).await;
        // And the nodes holding plain copies are told the same thing: what
        // to run, and that it is meant to be running. This is also how a
        // new image reaches them — the errand is the whole of what that
        // node runs for the service.
        self.tell_holders(project, service, Holding::AsPlaced).await;

        if let Some(instruction::Said::Database(said)) = &said {
            self.write_users_once_up(project, service, said, &mine, &up);
        }

        if first_address.is_some() {
            let (database, image) = (self.database.clone(), service.image.clone());
            tokio::spawn(async move { surplus::collect_image(&database, &image).await });
        }

        match (first_address, failure) {
            (Some(address), _) => Ok(Some(address)),
            (None, Some(error)) => Err(error),
            (None, None) if stopped || left => Ok(None),
            (None, None) => Err(DeployError::Refused(format!(
                "{} did not start anywhere",
                service.slug
            ))),
        }
    }

    /// One copy, with its outcome on its own row.
    ///
    /// Per replica and not per service: one copy failing to pull is not
    /// the service failing, and a page that said so would send somebody
    /// looking at the wrong container.
    async fn deploy_one(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
        said: Option<&instruction::Said>,
    ) -> DeployResult<Option<Ipv4Addr>> {
        let result = self.try_deploy(project, service, replica, said).await;

        match &result {
            Ok(address) => {
                let address = address.map(|address| address.to_string());
                replicas::set_address(&self.database, &replica.id, address.as_deref()).await?;
                replicas::set_last_error(&self.database, &replica.id, None).await?;
            }
            Err(error) => {
                let message = error.to_string();
                tracing::error!(service = %service.slug, slot = replica.slot, %message, "deploy failed");
                let serving = matches!(error, DeployError::NotFetched(_))
                    && matches!(
                        self.observe(project, service, replica).await,
                        Observed::Running { .. }
                    );
                match serving {
                    true => {
                        let message = crate::domain::policies::images::kept_running(&message);
                        replicas::set_last_error(&self.database, &replica.id, Some(&message))
                            .await?;
                    }
                    false => {
                        replicas::set_address(&self.database, &replica.id, None).await?;
                        replicas::set_last_error(&self.database, &replica.id, Some(&message))
                            .await?;
                    }
                }
            }
        }

        // A container that started and then died. The deployment
        // *worked* — containerd took it — so nothing above records
        // anything, and the console said `Stopped (exit 1)` with no
        // reason for an hour on a real node.
        //
        // Only for a managed engine, which is the case where the node
        // wrote the configuration and therefore owes an account of what
        // its own choices did.
        //
        // A store converges first, so a store that died says why rather than
        // that its API never answered.
        if let (Ok(Some(address)), true) = (&result, service.kind.is_store()) {
            match self.converge_store(service, *address).await {
                Ok(None) => {}
                Ok(Some(lost)) => {
                    replicas::set_last_error(&self.database, &replica.id, Some(&lost)).await?;
                }
                Err(reason) => {
                    tracing::warn!(service = %service.slug, %reason, "the store did not converge");
                    replicas::set_last_error(&self.database, &replica.id, Some(&reason)).await?;
                }
            }
        }
        if matches!(result, Ok(Some(_))) && service.kind.is_managed() {
            if let Some(reason) = self.died_saying(project, service, replica).await {
                replicas::set_last_error(&self.database, &replica.id, Some(&reason)).await?;
            }
        }
        result
    }

    /// Garage's files, from the store's row, when this service is a store.
    ///
    /// Refused while the node's switch is off, whatever asked: a store row
    /// can arrive in a backup or from another node, and neither is somebody
    /// on this machine deciding to run the engine.
    async fn prepare_store(
        &self,
        service: &Service,
        id: &str,
        said: Option<&instruction::Said>,
    ) -> DeployResult<Option<store::Prepared>> {
        if !service.kind.is_store() {
            return Ok(None);
        }
        if !crate::infra::node::settings::buckets_enabled(&self.database).await {
            return Err(DeployError::Refused(
                crate::domain::policies::garage::OFF.into(),
            ));
        }
        let row =
            crate::infra::repositories::object_stores::of_service(&self.database, &service.id)
                .await?
                .ok_or_else(|| {
                    DeployError::Refused(format!(
                        "{} is a store with no store row, and starting Garage without its secrets \
                     would be an empty store that looks like it worked",
                        service.slug
                    ))
                })?;
        if let Some(from) = &row.restored_from {
            self.bring_store(service, id, from).await?;
        }
        let row = match said {
            Some(instruction::Said::Store(said)) => instruction::store(&row, said),
            _ => row,
        };
        Ok(Some(store::prepare(
            &self.config.node.data_dir,
            id,
            &row,
            service.memory_limit,
        )?))
    }

    /// A store restored into a copy is made empty, and its volume arrives
    /// here, before Garage first starts on it. A backup at the schedule's
    /// destination is fetched first: that is minutes, and a form is not.
    ///
    /// What was fetched is removed once the volume holds it, so it is not
    /// a second copy of the whole store sitting on the disk; a volume
    /// already brought is not fetched again for the same reason.
    async fn bring_store(&self, service: &Service, id: &str, from: &str) -> DeployResult<()> {
        let volume = volumes::directory(
            &self.config.node.data_dir,
            id,
            crate::domain::policies::garage::DATA_VOLUME,
        );
        if volume
            .join(crate::domain::policies::garage::METADATA_DIR)
            .exists()
        {
            return Ok(());
        }
        let fetched = match crate::infra::backup::destination::Destination::parse(from) {
            Ok(remote) if remote.is_remote() => {
                let into = database::fetched_dir(&self.config.node.data_dir, id);
                tracing::info!(service = %service.slug, from = %remote.display(), "fetching a store's backup");
                crate::infra::backup::destination::fetch_dir(&remote, &into, &self.config)
                    .await
                    .map_err(|reason| {
                        DeployError::Refused(format!(
                            "the backup could not be fetched from {}: {reason}",
                            remote.display()
                        ))
                    })?;
                Some(into)
            }
            _ => None,
        };
        let base = fetched
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from(from));
        crate::infra::garage::bring_volume(
            &base.join(crate::domain::policies::garage::DATA_VOLUME),
            &volume,
        )
        .map_err(|error| {
            DeployError::Refused(format!(
                "the store's copy in {from} could not be put in place: {error}"
            ))
        })?;
        if let Some(fetched) = fetched {
            if let Err(error) = std::fs::remove_dir_all(&fetched) {
                tracing::warn!(directory = %fetched.display(), %error, "removing a fetched backup");
            }
        }
        Ok(())
    }

    async fn converge_store(
        &self,
        service: &Service,
        address: Ipv4Addr,
    ) -> Result<Option<String>, String> {
        let row =
            crate::infra::repositories::object_stores::of_service(&self.database, &service.id)
                .await
                .map_err(|error| error.to_string())?
                .ok_or("no store row")?;
        if row.restored_from.is_some() {
            crate::infra::garage::adopt(&self.database, &row, address)
                .await
                .map_err(|reason| {
                    format!("the restored copy's buckets are not rows yet: {reason}")
                })?;
        }
        crate::infra::garage::converge(&self.database, &row, address)
            .await
            .map_err(|reason| {
                format!("Garage started and did not take its buckets and keys: {reason}")
            })
    }

    /// What a container said, if it has already stopped saying it.
    ///
    /// Asked a moment after starting, which is when the configuration
    /// failures land: a `pg_hba.conf` Postgres will not parse, an
    /// argument it does not know, a data directory it refuses. A
    /// container that is still up after this answers `None` and is left
    /// alone — nothing here watches for a crash later, and the page
    /// reads the same log when it finds one stopped.
    async fn died_saying(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
    ) -> Option<String> {
        tokio::time::sleep(SETTLE).await;
        let Observed::Stopped { exit_code } = self.observe(project, service, replica).await else {
            return None;
        };

        let id = replica.container_id(&project.slug, &service.slug);
        Some(match logs::tail(&self.config.node.data_dir, &id, 1_000) {
            Some(said) => format!("it started and exited {exit_code}: {said}"),
            None => format!("it started and exited {exit_code}, saying nothing"),
        })
    }

    /// Whether the service has been stopped or deleted since `service`
    /// was read.
    async fn not_wanted(&self, service: &Service) -> DeployResult<bool> {
        Ok(services::find(&self.database, &service.id)
            .await?
            .is_none_or(|now| now.desired_state == DesiredState::Stopped))
    }

    /// The instruction this node starts a service's copies from: the one
    /// it builds for a service of its own, and the one another node sent
    /// for a service held for it. A copy held since before instructions
    /// were kept has none, and its rows say as much as the instruction
    /// that wrote them did.
    ///
    /// `None` for an engine with no row to build one from, which the
    /// deployment refuses in its own words.
    async fn instruction_here(
        &self,
        project: &Project,
        service: &Service,
    ) -> DeployResult<Option<instruction::Said>> {
        use instruction::Said;
        fn read<T: serde::de::DeserializeOwned>(kept: &Option<String>) -> Option<T> {
            kept.as_deref()
                .and_then(|kept| serde_json::from_str(kept).ok())
        }
        let kept = match service.is_ours() {
            true => None,
            false => services::held(&self.database, &service.id).await?,
        };
        if service.kind.is_store() {
            return Ok(match read(&kept) {
                Some(kept) => Some(Said::Store(kept)),
                None => stores::said_here(&self.database, service)
                    .await?
                    .map(Said::Store),
            });
        }
        if service.kind.is_database() {
            if let Some(kept) = read(&kept) {
                return Ok(Some(Said::Database(kept)));
            }
            let primary = self.primary_overlay(service).await?;
            let domain = crate::infra::node::settings::domain(&self.database).await;
            return Ok(
                standbys::said_here(&self.database, service, primary, domain)
                    .await?
                    .map(Said::Database),
            );
        }
        Ok(Some(Said::Host(match read(&kept) {
            Some(kept) => kept,
            None => self.said(project, service).await?,
        })))
    }

    /// What the first copy of a service here was started from, against
    /// the instruction this node holds for it now. `None` when there is no
    /// container to ask about.
    pub async fn started_from(
        &self,
        project: &Project,
        service: &Service,
    ) -> Option<instruction::Started> {
        let replica = self.mine(service).await.ok()?.into_iter().next()?;
        let client = Containerd::connect().await.ok()?;
        let id = replica.container_id(&project.slug, &service.slug);
        let labels = containers::labels(&client, &id).await.ok()??;
        let stored = services::find(&self.database, &service.id).await.ok()??;
        let said = self
            .instruction_here(project, &self.released(&stored).await)
            .await
            .ok()??;
        Some(instruction::started(&labels, &said))
    }

    /// Whether this copy already runs what its instruction says.
    ///
    /// A container with no label was started before there was one, and a
    /// deployment replaces it as every deployment used to.
    async fn runs_what_was_said(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
    ) -> bool {
        if !matches!(
            self.observe(project, service, replica).await,
            Observed::Running { .. }
        ) {
            return false;
        }
        let Ok(client) = Containerd::connect().await else {
            return false;
        };
        let id = replica.container_id(&project.slug, &service.slug);
        let labelled = matches!(
            containers::labels(&client, &id).await,
            Ok(Some(labels)) if labels.contains_key(instruction::LABEL)
        );
        labelled && self.started_as_asked(project, service, replica).await
    }

    /// The copies of a service this node is the one running.
    async fn mine(&self, service: &Service) -> DeployResult<Vec<Replica>> {
        Ok(replicas::of_service(&self.database, &service.id)
            .await?
            .into_iter()
            .filter(|replica| replica.is_here() && !replica.evicted())
            .collect())
    }

    /// Where each port this service publishes here is answered: by the
    /// kernel for a copy here, or carried by this process to one elsewhere.
    async fn published(&self, service: &Service) -> DeployResult<Vec<publish::Published>> {
        let primary_slot = match service.kind.is_database() {
            true => databases::of_service(&self.database, &service.id)
                .await?
                .map(|row| row.primary_slot),
            false => None,
        };
        let nodes = crate::infra::network::all(&self.database)
            .await
            .map_err(|error| DeployError::Refused(error.to_string()))?;
        Ok(publish::targets(&publish::Asked {
            kind: service.kind,
            ours: service.is_ours(),
            ports: &ports::of_service(&self.database, &service.id).await?,
            copies: &replicas::of_service(&self.database, &service.id).await?,
            primary_slot,
            nodes: &nodes,
        }))
    }

    /// Every port this copy is published on, as the rows say it should
    /// be right now.
    ///
    /// Pulled out of the deployment so that **something else can ask the
    /// same question**: reconciliation compares this against what the
    /// running container was created with, and a comparison whose two
    /// halves are computed by different code is a comparison that finds
    /// differences nobody made.
    async fn published_ports(
        &self,
        service: &Service,
        replica: &Replica,
    ) -> DeployResult<Vec<PortMapping>> {
        let ports = ports::of_service(&self.database, &service.id).await?;
        let published: Vec<PortMapping> = self
            .published(service)
            .await?
            .into_iter()
            .filter(|port| {
                matches!(&port.target, publish::Target::Here(slots) if slots.contains(&replica.slot))
            })
            .map(|port| PortMapping {
                host_port: port.host_port,
                container_port: port.container_port,
                // Every interface: this is the operator asking for the
                // port to be reachable, which is what publishing means.
                host_ip: None,
            })
            .collect();

        // A port for an edge somewhere else, when this service has a
        // name to serve. Bound to this node's overlay address and
        // nowhere else: the container stays on the private network, and
        // what can reach it is a node on the overlay — not the
        // internet, which a `0.0.0.0` port would have handed it to.
        //
        // A port with a hostname *here*, or any port at all on a
        // service that belongs to another node. The second half is not
        // a special case: a service that arrived on an errand has no
        // hostname here — the name belongs to the node that placed it,
        // and claiming it here would be this node answering for
        // somebody else's name. Reading only the first condition left
        // every replica placed on another node with no way in at all,
        // which was the whole point of placing it.
        //
        // A service of this node's own with no name is still skipped:
        // nothing would proxy to it, and opening a port for it would be
        // opening one nobody asked for.
        //
        // And a managed database with a copy on another node, which is
        // the third reason and arrived with them: what has to reach it
        // is not an edge but a standby, dialling the primary to follow
        // it. Same port, same address, same reason it is not `0.0.0.0`.
        let dialled_by_a_copy_elsewhere = service.kind.is_database()
            && replicas::of_service(&self.database, &service.id)
                .await?
                .iter()
                .any(|other| !other.is_here() && !other.evicted());

        // **Every one of them, each on its own overlay port.** One port per
        // copy reached only the first, so a copy elsewhere with two named
        // ports had both names sent to it — a store's public read arrived
        // at its S3 port. A database's standby dials the primary on its
        // first port, and that is still the only one it needs.
        let mut published = published;
        let named: Vec<u16> = ports
            .iter()
            .filter(|port| port.hostname.is_some())
            .map(|port| port.container_port)
            .collect();
        let mut reachable: Vec<u16> = match (named.is_empty(), service.is_ours()) {
            (false, _) => named,
            (true, false) => ports.iter().map(|port| port.container_port).collect(),
            (true, true) if dialled_by_a_copy_elsewhere => ports
                .first()
                .map(|port| port.container_port)
                .into_iter()
                .collect(),
            (true, true) => Vec::new(),
        };
        let mut seen = std::collections::BTreeSet::new();
        reachable.retain(|port| seen.insert(*port));
        // Not on an overlay means nothing elsewhere can reach this node
        // anyway, so there is nothing to open a port for.
        if let (false, Some(overlay)) = (reachable.is_empty(), self.overlay_address().await) {
            for container_port in reachable {
                let overlay_port =
                    replicas::ensure_overlay_port_for(&self.database, &replica.id, container_port)
                        .await?;
                published.push(PortMapping {
                    host_port: overlay_port,
                    container_port,
                    host_ip: Some(overlay.clone()),
                });
            }
        }

        Ok(published)
    }

    /// `None` is a copy that was not started because its service was
    /// stopped or deleted while this was under way.
    async fn try_deploy(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
        said: Option<&instruction::Said>,
    ) -> DeployResult<Option<Ipv4Addr>> {
        let client = Containerd::connect().await?;
        let id = replica.container_id(&project.slug, &service.slug);

        let credential = self.pulling(&service.image).await;

        // Before the running copy is taken down: a pull is minutes, and the
        // copy went on serving none of them. `nubo-testing` was down for the
        // whole sixteen minutes of a 1 GB pull on node-l1 (2026-11-17).
        //
        // And the intent is asked again after it, because a stop that
        // arrives during the fetch finds nothing new here yet to take down:
        // `nubo-testing` was stopped six minutes into a pull on node-l1, and
        // the pull then started it (Jorge, 2026-11-14).
        if let Err(error) =
            crate::infra::runtime::images::ensure(&client, &service.image, credential.as_ref())
                .await
        {
            return Err(DeployError::NotFetched(error.to_string()));
        }
        if self.not_wanted(service).await? {
            tracing::info!(
                service = %service.slug,
                slot = replica.slot,
                "stopped while its image was fetched; not started"
            );
            return Ok(None);
        }

        let index =
            crate::infra::repositories::projects::ensure_network_index(&self.database, &project.id)
                .await?;
        let net = ProjectNetwork::new(index)?;

        // The container before the network: a create that fails after
        // the address is allocated would leak the reservation, and the
        // teardown below is what stops that from accumulating.
        containers::remove(&client, &id).await?;

        let ports = ports::of_service(&self.database, &service.id).await?;
        let published = self.published_ports(service, replica).await?;
        // A published port is open the moment its container is, so the
        // list that guards it goes into the kernel first.
        crate::infra::firewall::converge(&self.database).await;
        self.keep_projects_apart(false).await;
        // Before the container, and before the network is even torn
        // down on a failure: a bind of a directory that is not there
        // fails inside the shim, where the message is about a mount
        // rather than about the directory nobody created.
        let declared: Vec<(String, String)> = match said {
            Some(instruction::Said::Host(said)) => said
                .volumes
                .iter()
                .map(|kept| (kept.name.clone(), kept.path.clone()))
                .collect(),
            // An engine's volume is its kind's, written beside its row by
            // whoever made that row.
            _ => volumes::of_service(&self.database, &service.id)
                .await?
                .into_iter()
                .map(|volume| (volume.name, volume.path))
                .collect(),
        };
        let mut mounts = self.mounts_for(&id, &declared)?;

        // The names of this project. The file has to exist before the
        // container does — a bind of something that is not there fails
        // inside the shim — and `sync_hosts` rewrites it in place from
        // then on, so a neighbour that appears later is reachable
        // without redeploying this.
        let hosts_file = hosts::path(&self.config.node.data_dir, &id);
        if !hosts_file.exists() {
            hosts::write(&self.config.node.data_dir, &id, &[])?;
        }
        if let Some(engine) = service.kind.engine() {
            // Inside the volume, and mounted writable: the one-shot
            // `chown` above works on this same directory, and a
            // read-only mount would refuse it.
            mounts.push(BindMount {
                source: database::tls_dir(&self.config.node.data_dir, &id),
                destination: engine.tls_dir().to_string(),
                read_only: false,
            });
        }
        mounts.push(BindMount {
            source: hosts_file,
            destination: "/etc/hosts".to_string(),
            // The node writes it. A container editing its own would be
            // editing something the next change overwrites anyway.
            read_only: true,
        });

        // This node's certificate authority, in every container it starts.
        //
        // Because a database's certificate is signed by it, and a client
        // that cannot verify a certificate is a client using `require`
        // instead of `verify-full` — which is encryption without identity.
        // `docs/naming.md` decided this ("the node mounts `local-ca.crt`
        // into every container it starts, so nothing in the image has to
        // know anything") and it had never been built: a connection string
        // naming `sslrootcert` would have pointed at a file that was not
        // there.
        //
        // Into the same directory a managed engine's files arrive in, so
        // there is one destination and one mount. Two binds on `/etc/wabot`
        // would be a race about which one wins.
        match self.authorities_for(service).await {
            Ok(pem) => {
                let dir = database::config_dir(&self.config.node.data_dir, &id);
                std::fs::create_dir_all(&dir)?;
                std::fs::write(dir.join("ca.crt"), pem)?;
                // A database mounts this directory itself, below.
                if !service.kind.is_managed() {
                    mounts.push(BindMount {
                        source: dir,
                        destination: postgres::CONFIG_MOUNT.to_string(),
                        read_only: true,
                    });
                }
            }
            // Not fatal. A container that cannot verify is a container
            // using `sslmode=require`, which is what every one of them did
            // until now.
            Err(error) => tracing::warn!(%error, "could not place the node's authority"),
        }

        // What only a managed engine needs: its generated files, its
        // tuning, its credentials and its role.
        let prepared = self
            .prepare_engine(project, service, replica, &net, said)
            .await?;
        // Written on the container below, so reconciliation can tell a
        // database started before the switch moved from one started
        // after it.
        let archiving = crate::infra::node::settings::archiving(&self.database).await;
        if let Some(prepared) = &prepared {
            mounts.extend(prepared.mounts.iter().cloned());
        }
        let store = self.prepare_store(service, &id, said).await?;
        if let Some(store) = &store {
            mounts.push(store.mount.clone());
        }

        // An address that will not move, for a container whose address
        // somebody wrote into a connection string. `None` for
        // everything else, which is every service that is not a
        // database — see `runtime::network::RESERVED_HOSTS`.
        //
        // Read again rather than off `replica`: `prepare_engine` reserves
        // one for a copy that had none, and the struct in hand predates
        // that. A second copy came up on whatever `host-local` had next
        // while `/etc/hosts` named its reservation, so the read pool's
        // name pointed at nobody until the next deployment. Found on a VM
        // node.
        let reserved = match replica.reserved_host {
            Some(host) => Some(host),
            None => replicas::find(&self.database, &replica.id)
                .await?
                .and_then(|found| found.reserved_host),
        };
        let wanted = reserved
            .map(|host| net.reserved_address(host))
            .transpose()?;

        let address = network::attach(&net, &id, &published, wanted).await?;

        self.write_resolv_conf()?;
        // Said already holds its groups' variables, and a held service has
        // no groups here to read.
        let mut env: Vec<(String, String)> = match said {
            Some(instruction::Said::Host(said)) => said.env.clone(),
            // An engine's environment is the node's to write, below.
            Some(_) => Default::default(),
            None => self.environment_of(service).await?,
        }
        .into_iter()
        .collect();
        // After the operator's, so the engine's own settings win. A
        // managed database's environment is the node's to write, and a
        // `POSTGRES_PASSWORD` from anywhere else is one the console
        // would then be showing the wrong value for.
        if let Some(prepared) = &prepared {
            env.extend(prepared.env.iter().cloned());
        }

        let request = ContainerRequest {
            command: store
                .as_ref()
                .map(|store| store.command.clone())
                .unwrap_or_default(),
            entrypoint: service
                .entrypoint
                .as_ref()
                .map(|line| line.words().to_vec()),
            cmd: service.command.as_ref().map(|line| line.words().to_vec()),
            args: prepared
                .as_ref()
                .map(|prepared| prepared.args.clone())
                .unwrap_or_default(),
            env,
            port: primary_port(&ports),
            network_ns: Some(network::netns_path(&id)),
            resolv_conf: Some(self.resolv_conf.clone()),
            mounts,
            memory_limit: service.memory_limit,
            memory_high: prepared
                .as_ref()
                .and_then(|prepared| prepared.memory_high)
                .or(store.as_ref().map(|store| store.memory_high)),
            cpu_millicores: service.cpu_millicores,
            // What this container is being published on, written on it.
            // Reconciliation reads it back and compares — the one thing
            // it never checked was whether the ports it opened are the
            // ports the rows now ask for, so a mapping could be right
            // in the database and absent on the machine with nothing
            // saying so.
            labels: std::collections::BTreeMap::from([
                (PORTS_LABEL.to_string(), network::render(&published)),
                (
                    ARCHIVING_LABEL.to_string(),
                    match service.kind == Kind::Postgres {
                        true => archiving.to_string(),
                        false => String::new(),
                    },
                ),
            ])
            .into_iter()
            .chain(said.map(|said| (instruction::LABEL.to_string(), said.digest())))
            .collect(),
            shm_size: prepared.as_ref().and_then(|prepared| prepared.shm_size),
            cgroups_path: None,
        };

        // The certificate, before the server that reads it, covering
        // every name a client can connect to and still have `verify-full`
        // pass. From `certificate_names`, the one list `/etc/hosts` and
        // the renewal pass also use: this built its own, without the read
        // pool or a chosen name, so the pool's connection string failed
        // `verify-full` and a renamed database went back to its old
        // certificate at every deployment. Found on a VM node.
        if let Some(prepared) = &prepared {
            self.check_engine_image(&client, service, &prepared.version, credential.as_ref())
                .await?;
            let names = self.certificate_names(project, service).await;
            self.place_certificate(&client, service, &names, &id)
                .await?;
        }

        // A copy being restored gets its base backup unpacked first, for
        // the same reason a standby gets seeded: the container is a
        // server that expects to find a data directory, and this is
        // where it comes from. Skipped once the volume holds one —
        // recovery is Postgres's business from there, and it deletes
        // `recovery.signal` itself when it finishes.
        if let Some(prepared) = &prepared {
            if let Some(restoring) = &prepared.restoring {
                if !database::seeded(&self.config.node.data_dir, &id) {
                    self.unpack_base(&client, service, &id, restoring).await?;
                }
            }
        }

        // A standby with an empty volume gets the primary copied into
        // it first. Before the container, because the container is the
        // server that expects to find a data directory there — and
        // before the network, because the seed has none of its own.
        if let Some(prepared) = &prepared {
            // A standby whose ceiling has come down since it was seeded
            // cannot start at the new one — the log it still has to
            // replay records the primary's old value, and Postgres
            // refuses rather than replay it with less. The directory is
            // finished; a fresh copy of the primary, which is already
            // at the new rung, has no such record in it. See
            // `database::outgrown`.
            if prepared.role == postgres::Role::Standby
                && database::outgrown(&self.config.node.data_dir, &id, prepared.max_connections)
            {
                tracing::warn!(
                    service = %service.slug,
                    slot = replica.slot,
                    max_connections = prepared.max_connections,
                    "this copy's ceiling came down; copying the primary in again"
                );
                database::discard_standby_data(&self.config.node.data_dir, &id)
                    .map_err(|error| DeployError::Refused(error.to_string()))?;
            }
            if prepared.role == postgres::Role::Standby
                && !database::seeded(&self.config.node.data_dir, &id)
            {
                let row = databases::of_service(&self.database, &service.id)
                    .await?
                    .ok_or_else(|| DeployError::Refused("no engine row".into()))?;
                let endpoint = prepared.primary_endpoint.clone().ok_or_else(|| {
                    DeployError::Refused(format!(
                        "the primary of {} has no address this node can reach yet",
                        service.slug
                    ))
                })?;
                self.seed_standby(&client, service, &row, &id, endpoint, replica.slot)
                    .await?;
            }
            // From the rows, every time. A standby that was promoted
            // would have had this deleted by Postgres, and recreating it
            // is how a promotion gets undone — which is why promoting
            // has to move `primary_slot` rather than touch the volume.
            if prepared.role == postgres::Role::Standby {
                database::write_standby_signal(&self.config.node.data_dir, &id)?;
                // After the seed, so a directory that has just arrived
                // from the primary is recorded at the value it is about
                // to run at.
                database::record_ceiling(&self.config.node.data_dir, &id, prepared.max_connections);
            }
        }

        // The log first, emptied: what a container says while failing
        // is the only thing that explains it, and containerd discards
        // it unless it is given somewhere to put it.
        //
        // Every container, not only a managed engine. That restriction
        // was about the disk — nothing bounded the file — and the page
        // it left behind told the owner of a plain container that its
        // output had not been kept and to deploy it again, which could
        // never work. `logs::sweep` is the bound now, and it belongs to
        // the disk rather than to who wrote the configuration.
        //
        // **`resume`, not `prepare`.** This used to truncate, so every
        // deployment threw away the evidence of why the last one had to
        // happen. A restart is precisely when somebody wants what came
        // before it.
        let log = logs::resume(&self.config.node.data_dir, &id).ok();
        // Which of the two schemes this container's output takes. The
        // stamping one puts a reader between the container and its file
        // — see `cli::log_writer` — so it is per service and off
        // unless somebody chose it.
        let log_uri = log.as_ref().map(|path| match service.log_timestamps {
            true => logs::stamping_uri(path),
            false => logs::uri(path),
        });

        match containers::run(
            &client,
            &id,
            &service.image,
            &request,
            credential.as_ref(),
            log_uri.as_deref(),
        )
        .await
        {
            Ok(status) => {
                tracing::info!(
                    service = %service.slug,
                    project = %project.slug,
                    pid = status.pid,
                    %address,
                    "deployed"
                );
                Ok(Some(address))
            }
            Err(error) => {
                // The namespace and the address go back, or the next
                // attempt starts from a half-built state and the /24
                // fills up with reservations for containers that never
                // existed.
                network::detach(&net, &id).await;
                Err(error.into())
            }
        }
    }

    /// Bring a service back to what it was running.
    async fn restore(&self, project: &Project, service: &Service) -> bool {
        self.deploy(project, service, None).await.is_ok()
    }

    /// The service pointed at its current release, when it has one.
    ///
    /// What every door that runs or describes a service without naming a
    /// release asks: a deployment, a restart, and the instruction another
    /// node runs a copy from. The row's `image` keeps naming the tag it
    /// watches, because that is what the next push is matched against.
    pub async fn released(&self, service: &Service) -> Service {
        let releases = releases::of_service(&self.database, &service.id)
            .await
            .unwrap_or_default();
        match Release::current(&releases, &service.image) {
            Some(release) => Service {
                image: release.pinned(),
                ..service.clone()
            },
            None => service.clone(),
        }
    }

    /// Deploy one specific release.
    ///
    /// The image is the release's *digest*, not the tag it arrived
    /// under: a tag moves, and a deployment that resolved one again at
    /// run time would not be the release anybody chose. This is also
    /// what makes a rollback a rollback.
    pub async fn deploy_release(
        &self,
        service: &Service,
        release: &Release,
        asked_at: Option<i64>,
    ) {
        let Ok(Some(project)) =
            crate::infra::repositories::projects::find(&self.database, &service.project_id).await
        else {
            tracing::warn!(service = %service.slug, "no project for this service");
            return;
        };

        // A copy of the row pointed at the pinned reference. The
        // service's own `image` keeps naming the tag it watches —
        // changing it here would make the next push look like it was
        // for a different repository.
        let pinned = Service {
            image: release.pinned(),
            ..service.clone()
        };

        if self.deploy(&project, &pinned, asked_at).await.is_ok() {
            if let Err(error) = releases::mark_deployed(&self.database, &release.id).await {
                tracing::error!(%error, "could not record which release is running");
            }
        }
    }

    /// Stop a service and take it off the network.
    ///
    /// Records `stopped` as the intent, so a reconcile does not start
    /// it again ten seconds later.
    /// Stop one copy and take it off the network, leaving the rest of
    /// the service alone.
    ///
    /// Without the desired state, deliberately: that is the *service's*
    /// intent, and one copy going away is not the service being
    /// stopped. Used when a node is told it no longer runs a slot — the
    /// others it holds keep running.
    pub async fn stop_replica(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
    ) -> DeployResult<()> {
        let id = replica.container_id(&project.slug, &service.slug);
        let client = Containerd::connect().await?;

        containers::stop(&client, &id, STOP_GRACE).await?;
        containers::remove(&client, &id).await?;
        if let Some(net) = self.network_of(project).await {
            network::detach(&net, &id).await;
        }
        replicas::set_address(&self.database, &replica.id, None).await?;
        self.sync_routes().await;

        tracing::info!(service = %service.slug, slot = replica.slot, "stopped one copy");
        Ok(())
    }

    /// Whether the running container was started with what the rows now
    /// say.
    ///
    /// Both halves come from `published_ports` and `network::render` —
    /// the same two functions the deployment used — so a difference here
    /// is a difference in the rows and never in the spelling.
    ///
    /// True when there is nothing to compare against: a container from
    /// before this was written carries no label, and redeploying every
    /// container on the node once because of that would be this check
    /// doing more damage than the drift it looks for.
    async fn started_as_asked(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
    ) -> bool {
        let id = replica.container_id(&project.slug, &service.slug);
        let Ok(client) = Containerd::connect().await else {
            return true;
        };
        let labels = match containers::labels(&client, &id).await {
            Ok(Some(labels)) => labels,
            // No container, or a runtime that will not answer: neither
            // is this question's to report on.
            Ok(None) | Err(_) => return true,
        };

        // A container from before the label carries none and is left as it
        // is, so the release that brought it recreates nothing at its first
        // start. One started by a version that read less of its
        // instruction is replaced: this is where a node that has just been
        // updated takes up what it used to read past.
        let released = self.released(service).await;
        if let Ok(Some(said)) = self.instruction_here(project, &released).await {
            if instruction::started(&labels, &said) == instruction::Started::Otherwise {
                return false;
            }
        }

        // Once per container, at the first boot of a version with the guard:
        // the label names the parent, never its limits, so a later boot or
        // a changed reserve recreates nothing.
        let guard = crate::infra::runtime::guard::Driver::detect().label();
        if labels
            .get(crate::infra::runtime::guard::LABEL)
            .map(String::as_str)
            != Some(guard)
        {
            return false;
        }

        // Archiving first, because it is the cheaper question and the
        // one an upgrade changes: the default flipped once pruning
        // existed, and every database already running was started
        // without it.
        if service.kind == Kind::Postgres {
            if let Some(applied) = labels.get(ARCHIVING_LABEL) {
                let wanted = crate::infra::node::settings::archiving(&self.database).await;
                if applied != &wanted.to_string() {
                    return false;
                }
            }
        }

        let Some(applied) = labels.get(PORTS_LABEL) else {
            return true;
        };
        match self.published_ports(service, replica).await {
            Ok(wanted) => applied == &network::render(&wanted),
            // The rows could not be read, which is not the container's
            // fault and not a reason to replace it.
            Err(_) => true,
        }
    }

    /// What this node has promised, and what it has left.
    ///
    /// **A ceiling is also a reservation.** There is deliberately no
    /// second number for a request — see `migrations/0038_cpu_limit.sql`
    /// — so what a service may take is what the node counts against
    /// itself when deciding whether it can take another.
    ///
    /// Counted per *replica* rather than per service: a service with
    /// three copies here costs three times its ceiling, which is what it
    /// actually costs. And only the copies here — a copy elsewhere is
    /// that node's promise to keep.
    ///
    /// A service with no ceiling counts as nothing, which is the honest
    /// answer and an uncomfortable one: it can take everything and the
    /// arithmetic cannot see it. The page says so rather than quietly
    /// pretending the sum means more than it does.
    ///
    /// A stopped service counts as nothing too — see [`Service::promises`].
    pub async fn committed(&self) -> Committed {
        self.tally(None).await
    }

    /// What one service's copies add to [`Self::committed`], by the same
    /// walk, so the part can never disagree with the sum it comes out of.
    pub async fn held_here(&self, service_id: &str) -> Committed {
        self.tally(Some(service_id)).await
    }

    async fn tally(&self, only: Option<&str>) -> Committed {
        let (Ok(services), Ok(mine)) = (
            services::all(&self.database, None).await,
            replicas::here(&self.database).await,
        ) else {
            return Committed::default();
        };

        let mut committed = Committed::default();
        for replica in mine
            .iter()
            .filter(|replica| !replica.evicted())
            .filter(|replica| only.is_none_or(|id| replica.service_id == id))
        {
            let Some(service) = services
                .iter()
                .find(|s| s.id == replica.service_id)
                .filter(|service| service.promises())
            else {
                continue;
            };
            match service.memory_limit {
                Some(bytes) => committed.memory += bytes,
                None => committed.unbounded += 1,
            }
            if let Some(millicores) = service.cpu_millicores {
                committed.cpu += millicores;
            }
        }
        committed
    }

    /// Whether every node holding a copy of this service can keep it at
    /// this ceiling, or the first that cannot and why.
    ///
    /// `None` is yes. The reason is a sentence somebody can act on,
    /// which is this project's rule about errors and matters more here
    /// than usual: "refused" without a number is a form somebody fights
    /// with by trying smaller values.
    ///
    /// **Asked of the nodes running the copies, not of this one.** It used
    /// to ask here alone, counting one copy when there was none, so a
    /// service that ran only on node-l1 had its ceiling judged by node-0's
    /// memory. Another node is answered from what it last reported, and it
    /// asks again with its own meters when the ceiling arrives.
    ///
    /// This half gathers; [`fits`] decides.
    pub async fn room_for_every_copy(
        &self,
        service: &Service,
        memory: Option<u64>,
    ) -> Option<String> {
        let Ok(copies) = replicas::of_service(&self.database, &service.id).await else {
            return None;
        };
        let mut by_node: std::collections::BTreeMap<Option<&str>, u64> = Default::default();
        for copy in copies.iter().filter(|copy| !copy.evicted()) {
            *by_node.entry(copy.node_id.as_deref()).or_default() += 1;
        }
        for (node_id, copies) in by_node {
            let node = match node_id {
                None => None,
                Some(id) => match crate::infra::network::find(&self.database, id).await {
                    Ok(Some(node)) => Some(node),
                    _ => continue,
                },
            };
            if let Some(refusal) = self.room_on(node.as_ref(), service, memory, copies).await {
                return Some(refusal);
            }
        }
        None
    }

    /// Whether `node` — `None` is this one — has room for `copies` copies of
    /// this service at `memory` each, counting what it holds of it now.
    ///
    /// **The one question about a machine's room**, asked with what the
    /// node would be left holding, before the rows change. A ceiling, a
    /// start and a placement each asked in their own way, and the placement
    /// form asked "one more" per copy it moved: two copies moved to one
    /// node asked once each and both passed, a copy brought to this node
    /// was not asked about at all, and neither was a copy added here.
    ///
    /// Of this node it is exact, from its meters. Of another it is a
    /// forecast from what that node last reported, and that node asks the
    /// same function again, with its own meters, when the instruction
    /// arrives. `None` back from one that has not reported: what cannot be
    /// measured is not enforced.
    pub async fn room_on(
        &self,
        node: Option<&crate::infra::network::Node>,
        service: &Service,
        memory: Option<u64>,
        copies: u64,
    ) -> Option<String> {
        let Some(node) = node.filter(|node| !node.is_self) else {
            let held = self.held_here(&service.id).await;
            return self
                .rooms_here(held)
                .await
                .admits(memory, copies, "this node");
        };
        let capacity = node.capacity.as_ref()?;
        let there = replicas::of_service(&self.database, &service.id)
            .await
            .ok()?
            .iter()
            .filter(|copy| !copy.evicted() && copy.node_id.as_deref() == Some(&*node.id))
            .count();
        let held = match services::find(&self.database, &service.id).await {
            Ok(Some(stored)) if stored.promises() => Committed {
                memory: stored
                    .memory_limit
                    .unwrap_or(0)
                    .saturating_mul(there as u64),
                cpu: stored
                    .cpu_millicores
                    .unwrap_or(0)
                    .saturating_mul(u32::try_from(there).unwrap_or(u32::MAX)),
                unbounded: 0,
            },
            _ => Committed::default(),
        };
        Rooms::reported(capacity, held).admits(memory, copies, &node.name)
    }

    /// Whether `node` can take one more copy this size — `None` or this
    /// node's own row is here.
    ///
    /// One more, so nothing comes back out first: the copies already there
    /// stay where they are. What a new service's first copy, a copy moved
    /// and a copy added all ask.
    ///
    /// `None` back from a node that has not reported its room. What
    /// cannot be measured is not enforced, which is the same rule the
    /// unreadable local meter follows — and the reason a *selector* has
    /// to ask a different question, because not refusing is not the same
    /// as being worth choosing.
    pub async fn room_for_one_more(
        &self,
        node: Option<&crate::infra::network::Node>,
        memory: Option<u64>,
    ) -> Option<String> {
        match node.filter(|node| !node.is_self) {
            None => self
                .rooms_here(Committed::default())
                .await
                .admits(memory, 1, "this node"),
            Some(node) => Rooms::reported(node.capacity.as_ref()?, Committed::default())
                .admits(memory, 1, &node.name),
        }
    }

    /// Whether a service nobody has made yet may be, or why not: its
    /// organisation's quota, then the node its first copy goes on — `None`
    /// is this one.
    ///
    /// **Asked by everything that makes one, whatever it is.** The two
    /// questions stood in the use case behind the form for a plain service
    /// and nowhere else, so a database, a store and a copy restored beside
    /// either were never asked. With 2 MB left to promise, a VM node made
    /// and started a 64 MB Valkey, a 128 MB PostgreSQL restored beside its
    /// original and a 256 MB store (2026-12-22), and what then decides which
    /// container dies is the kernel, for every project on the machine.
    pub async fn room_to_make(
        &self,
        project: &Project,
        first_on: Option<&crate::infra::network::Node>,
        ceilings: crate::domain::entities::service::Ceilings,
        disk: Option<u64>,
    ) -> Result<(), String> {
        if let Some(refusal) = quotas::admits_a_new_one(&self.database, project, ceilings, disk)
            .await
            .map_err(|error| error.to_string())?
        {
            return Err(refusal);
        }
        match self
            .room_for_one_more(first_on, Some(ceilings.memory))
            .await
        {
            Some(refusal) => Err(refusal),
            None => Ok(()),
        }
    }

    /// Whether a stopped service may start again, or why not.
    ///
    /// Stopping took its copies to none, so starting is a promise like
    /// making it: asked of the organisation's quota and of every node
    /// holding a copy, before anything runs. A service already running
    /// promises nothing new, and a copy another node placed here was
    /// admitted by this node's meters when its errand arrived.
    pub async fn room_to_start(&self, project: &Project, service: &Service) -> Option<String> {
        let stored = services::find(&self.database, &service.id).await.ok()??;
        if stored.promises() || stored.origin_node_id.is_some() {
            return None;
        }
        let copies = replicas::of_service(&self.database, &stored.id)
            .await
            .ok()?
            .iter()
            .filter(|replica| !replica.evicted())
            .count() as u64;
        if copies == 0 {
            return None;
        }
        match quotas::admits(
            &self.database,
            project,
            &stored,
            stored.memory_limit,
            stored.cpu_millicores,
            None,
            copies,
        )
        .await
        {
            Ok(Some(refusal)) => return Some(refusal),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "could not read the organisation's quota"),
        }
        self.room_for_every_copy(&stored, stored.memory_limit).await
    }

    /// What this node may still promise in memory, or `None` when it
    /// cannot read its own meters.
    pub async fn memory_left_here(&self) -> Option<u64> {
        let total = measured_total();
        if total == 0 {
            return None;
        }
        let reserve = crate::infra::node::settings::memory_reserve(&self.database).await;
        Some(
            crate::domain::policies::presets::allocatable_memory(total, reserve)
                .saturating_sub(self.committed().await.memory),
        )
    }

    /// This node's own two ceilings, from its meters rather than a row.
    ///
    /// `held` is what the service being asked about already adds to them:
    /// [`Self::held_here`] for a ceiling changing, nothing for one more copy.
    pub async fn rooms_here(&self, held: Committed) -> Rooms {
        let committed = self.committed().await;
        let total = measured_total();
        // What the operator said this machine keeps for itself, read here
        // rather than inside the arithmetic: `presets` is pure and stays
        // that way.
        let reserved_memory = crate::infra::node::settings::memory_reserve(&self.database).await;
        let reserved_cpu = crate::infra::node::settings::cpu_reserve(&self.database).await;
        let cores = crate::infra::node::cpu::allocatable_millicores(reserved_cpu);
        Rooms {
            memory: Room {
                allocatable: crate::domain::policies::presets::allocatable_memory(
                    total,
                    reserved_memory,
                ),
                known: total > 0,
                committed: committed.memory,
                held: held.memory,
            },
            cpu: Room {
                allocatable: u64::from(cores),
                known: cores > 0,
                committed: u64::from(committed.cpu),
                held: u64::from(held.cpu),
            },
        }
    }

    /// Write what services may take together into the kernel, from the same
    /// reserves `rooms_here` refuses a promise with.
    pub async fn guard(&self) -> Result<String, String> {
        let limits = crate::infra::runtime::guard::Limits::of(
            crate::infra::node::memory::total(),
            crate::infra::node::settings::memory_reserve(&self.database).await,
            crate::infra::node::cpu::cores(),
            crate::infra::node::settings::cpu_reserve(&self.database).await,
            crate::infra::runtime::guard::threads(),
        );
        crate::infra::runtime::guard::converge(limits).await
    }

    /// Whether each copy of this service keeps a directory of its own on
    /// the node it runs on, which nothing carries to another.
    ///
    /// A row that cannot be read is taken for one that keeps: wrong that
    /// way, a move is refused; wrong the other way, a copy starts empty.
    pub async fn keeps_volumes(&self, service: &Service) -> bool {
        !service.kind.is_managed()
            && volumes::of_service(&self.database, &service.id)
                .await
                .map_or(true, |kept| !kept.is_empty())
    }

    /// Every machine a copy of this service could go on.
    ///
    /// The gathering half of the scheduler; [`planner::choose`] is the
    /// deciding half and is pure, so the arithmetic somebody would argue
    /// with can be tested without a network.
    ///
    /// Three things it is careful about:
    ///
    /// - **Consent before capacity.** `candidates_for` first, so a node
    ///   with plenty of room that never agreed to run this is not
    ///   offered — which is what produced an errand nobody would collect
    ///   while the page said the copy was placed.
    /// - **This node's own room is read live**, because its row
    ///   deliberately carries no reading: it can look, so a stored copy
    ///   would be a second answer able to go stale. A planner reading
    ///   the row would never choose the machine it is running on.
    /// - **A node that has not said what it has is left out.** Not
    ///   refused — somebody may still name it by hand — but not chosen,
    ///   because sending work to a machine you know nothing about is
    ///   guessing. Same for one nothing has been heard from lately: the
    ///   answer is stale rather than wrong, and stale is fine for a page
    ///   and not for a decision.
    pub async fn candidates(&self, service: &Service) -> Vec<planner::Candidate> {
        let Ok(nodes) = crate::infra::network::candidates_for(
            &self.database,
            service.kind.placement_capability(),
        )
        .await
        else {
            return Vec::new();
        };
        let (Ok(here), Ok(elsewhere), Ok(of_service)) = (
            replicas::here(&self.database).await,
            replicas::elsewhere(&self.database).await,
            // Every copy of *this* service including the thrown-out
            // ones, which the two above filter away — and an eviction is
            // exactly what has to be remembered here.
            replicas::of_service(&self.database, &service.id).await,
        ) else {
            return Vec::new();
        };
        let mine = self.rooms_here(Committed::default()).await;
        let unbounded_here = self.committed().await.unbounded;
        let keeps = self.keeps_volumes(service).await;

        let mut candidates = Vec::new();
        for node in nodes {
            // It would read past the volumes and start the copy empty.
            if keeps
                && !node.is_self
                && !crate::infra::network::errand::keeps_volumes(node.version.as_deref())
            {
                continue;
            }
            let held: Vec<&crate::domain::entities::replica::Replica> = match node.is_self {
                true => here.iter().collect(),
                false => elsewhere
                    .iter()
                    .filter(|replica| replica.node_id.as_deref() == Some(&*node.id))
                    .collect(),
            };
            let rooms = match node.is_self {
                true => mine,
                false => match &node.capacity {
                    Some(capacity) => Rooms::reported(capacity, Committed::default()),
                    None => continue,
                },
            };
            // A copy thrown off there is a decision by whoever holds
            // that machine, and it outlives the row's usefulness — which
            // is why this asks the whole service rather than the
            // survivors, since `here` and `elsewhere` drop the evicted.
            let evicted_here = of_service.iter().any(|replica| {
                replica.evicted()
                    && replica.node_id.as_deref() == (!node.is_self).then_some(&*node.id)
            });
            candidates.push(planner::Candidate {
                node: (!node.is_self).then(|| node.id.clone()),
                name: node.name.clone(),
                rooms,
                of_this_service: held
                    .iter()
                    .filter(|replica| replica.service_id == service.id)
                    .count() as u32,
                replicas: held.len() as u32,
                // How much of that machine's arithmetic is a floor
                // rather than a total. Its own answer when it is this
                // node, and what it reported when it is not.
                unbounded: match node.is_self {
                    true => u32::try_from(unbounded_here).unwrap_or(u32::MAX),
                    false => node.capacity.map_or(0, |room| room.unbounded),
                },
                evicted_here,
                draining: node.draining_at.is_some(),
            });
        }
        candidates
    }

    /// The copies of this service that are not answering, by replica id.
    ///
    /// The edge probes upstream *addresses*; a page shows replica
    /// *rows*. This is the join, and it derives nothing of its own —
    /// `upstreams::reached` is the same function that told the edge
    /// where to send, so the address asked about is the address probed.
    ///
    /// Empty when this node routes nothing for the service, which is
    /// the ordinary case for a node that owns it and had it served
    /// elsewhere: health is known by the node doing the proxying, and
    /// this one has no opinion to offer.
    pub async fn not_answering(&self, service: &Service) -> Vec<String> {
        let Some(routes) = &self.routes else {
            return Vec::new();
        };
        let health = routes.health();
        let down: Vec<std::net::SocketAddr> = health
            .down()
            .into_iter()
            .map(|(address, _)| address)
            .collect();
        if down.is_empty() {
            return Vec::new();
        }

        let (Ok(placements), Ok(ports)) = (
            replicas::of_service(&self.database, &service.id).await,
            ports::of_service(&self.database, &service.id).await,
        ) else {
            return Vec::new();
        };
        let nodes = crate::infra::network::all(&self.database)
            .await
            .unwrap_or_default();

        let mut failing = Vec::new();
        for port in &ports {
            for (replica, address) in upstreams::reached(
                upstreams::Reader::Here,
                &placements,
                &nodes,
                port.container_port,
            ) {
                let down = address.parse().is_ok_and(|address| down.contains(&address));
                if down && !failing.contains(&replica) {
                    failing.push(replica);
                }
            }
        }
        failing
    }

    /// Everything on this node's disk that no copy claims.
    ///
    /// A copy leaves four things behind and until now only one of them
    /// was ever looked for. `volumes::orphans` has reported unclaimed
    /// data since databases existed, and the configuration written for
    /// a container, the names it was given and what it said were in no
    /// list at all — so a node that has moved copies around keeps a file
    /// per container that ever ran on it, and nothing says so. There is
    /// one on the Ubuntu test node for a replica that moved to Alpine.
    ///
    /// Reported, never removed, which is the rule the volume half
    /// already followed: a directory whose rows are missing for a reason
    /// nobody has understood yet is one somebody can still recover from.
    /// The three small ones hold nothing anybody wants back — they are
    /// rebuilt from the rows — but a thing this node cannot explain is
    /// not a thing it should delete on sight.
    /// Every copy of a service this node claims, and whether its engine
    /// copies its own volume.
    ///
    /// **One derivation, because three places had grown their own.**
    /// `doctor` compared the disk against its list, `backup` decided what
    /// to copy from its list, and `clean` was about to remove things
    /// according to a third — and `doctor`'s own comment already said why
    /// that is a mistake: two answers to "what is claimed" means a
    /// disagreement that reads as *this data belongs to nothing*, which
    /// is the sentence before somebody deletes it.
    ///
    /// `None` when the rows could not be read, and it must stay `None`
    /// rather than becoming an empty list: every caller reads absence
    /// from this as "nothing claims that", and a failed query is not
    /// evidence of that. It is what stops a broken database from turning
    /// into an empty backup or a `clean` that removes a running node's
    /// volumes.
    pub async fn claimed(database: &SqliteDatabase) -> Option<Vec<Claim>> {
        let (Ok(projects), Ok(services), Ok(mine)) = (
            crate::infra::repositories::projects::all(database).await,
            crate::infra::repositories::services::all(database, None).await,
            crate::infra::repositories::replicas::here(database).await,
        ) else {
            return None;
        };

        Some(
            mine.iter()
                .filter_map(|replica| {
                    let service = services.iter().find(|s| s.id == replica.service_id)?;
                    let project = projects.iter().find(|p| p.id == service.project_id)?;
                    Some(Claim {
                        container: replica.container_id(&project.slug, &service.slug),
                        service: service.id.clone(),
                        managed: service.kind.is_database(),
                    })
                })
                .collect(),
        )
    }

    pub fn leftovers(data_dir: &std::path::Path, claims: &[Claim]) -> Vec<(&'static str, PathBuf)> {
        let live = &Claim::containers(claims);
        let mut found: Vec<(&'static str, PathBuf)> = volumes::orphans(data_dir, live)
            .into_iter()
            .map(|path| ("data", path))
            .collect();

        // The other three are named after the container id exactly —
        // a directory for the generated configuration, a file for the
        // names, a file for the output with `.log` after it.
        for (kind, directory, suffix) in [
            ("config", "config", ""),
            ("hosts", "hosts", ""),
            ("log", "logs", ".log"),
        ] {
            let Ok(entries) = std::fs::read_dir(data_dir.join(directory)) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                // A rotated log is `<id>.log.2`, so stripping `.log`
                // fails and the file was invisible to this — immortal
                // and unreported, which is the worst pair. The generation
                // number comes off first, and only when what is left ends
                // in `.log`, so a replica called `web.2` is not read as a
                // generation of `web`.
                let name = match suffix == ".log" {
                    true => match name.rsplit_once('.') {
                        Some((rest, tail))
                            if tail.parse::<usize>().is_ok() && rest.ends_with(".log") =>
                        {
                            rest.to_string()
                        }
                        _ => name,
                    },
                    false => name,
                };
                let Some(id) = name.strip_suffix(suffix) else {
                    continue;
                };
                if !live.iter().any(|claimed| claimed == id) {
                    found.push((kind, entry.path()));
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(data_dir.join("wal")) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if !claims.iter().any(|claim| claim.service == name) {
                    found.push(("archive", entry.path()));
                }
            }
        }
        found.sort_by(|left, right| left.1.cmp(&right.1));
        found
    }

    /// Take one copy away for good: stop it, let go of what it held,
    /// and drop its row.
    ///
    /// **A standby's data directory goes with the row.** It holds a copy
    /// of the primary and nothing of its own, and a slot filled again
    /// later gets the same container id — so the directory left behind
    /// is adopted rather than seeded, and it fails in two ways that both
    /// read as the database being broken: the parameters recorded in the
    /// log it has not replayed (see `database::outgrown`), and a
    /// replication slot dropped meanwhile, whose write-ahead log the
    /// primary has long since recycled.
    ///
    /// Reported by Jorge, who did the reasonable thing with a standby
    /// that would not start — took the copies down to one and back to
    /// two — and got the identical failure back, because the second
    /// standby was the first one's directory.
    ///
    /// Never the primary's, and never a plain service's volume:
    /// `volumes::discard` has exactly one other caller, a deletion
    /// somebody confirmed. A *stop* keeps everything — this is removal.
    pub async fn forget_replica(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
    ) -> DeployResult<()> {
        if let Err(error) = self.stop_replica(project, service, replica).await {
            // Reported and carried on from: the row is going either way,
            // and a container this node could not reach must not keep it
            // listed as something it runs.
            tracing::warn!(slot = replica.slot, %error, "stopping a copy that was dropped");
        }

        let id = replica.container_id(&project.slug, &service.slug);
        if service.kind.is_database() {
            let primary = databases::of_service(&self.database, &service.id)
                .await?
                .map(|row| row.primary_slot);
            if primary.is_some_and(|slot| slot != replica.slot) {
                if let Err(error) = volumes::discard(&self.config.node.data_dir, &id) {
                    tracing::warn!(container = %id, %error, "discarding a standby's data");
                }
            }
        }

        // And the three small things a copy leaves beside its data: the
        // configuration written for it, the names it was given, and what
        // it said. None is worth keeping — every one is rebuilt from the
        // rows at the next deployment — and none of them is ever removed
        // by anything else, because the only other caller of these is a
        // deletion of the whole service. So a node that has moved copies
        // around keeps a file per container that ever ran on it: there
        // is one on the Ubuntu node right now for a replica that went to
        // Alpine.
        database::discard(&self.config.node.data_dir, &id);
        hosts::discard(&self.config.node.data_dir, &id);
        logs::discard(&self.config.node.data_dir, &id);

        replicas::remove(&self.database, &replica.id).await?;
        Ok(())
    }

    pub async fn stop(&self, project: &Project, service: &Service) -> DeployResult<()> {
        // The intent first, so a reconcile arriving mid-stop does not
        // start back what is being taken down.
        services::set_desired_state(&self.database, &service.id, DesiredState::Stopped).await?;
        services::set_last_error(&self.database, &service.id, None).await?;

        // The other machines next, and **before containerd** on purpose:
        // the instruction is the intent, so it belongs with it, and a node
        // whose own runtime will not answer must still be able to say
        // "stop" to the nodes running the rest of this service. Below this
        // line the first thing that fails returns.
        //
        // Both, because a service is told by one of them and a database by
        // the other, and each declines what is not its business. Leaving
        // the second one out is how a database Jorge stopped went on being
        // followed by a standby on another machine: `tell_holders` returns
        // at once for a managed kind, `dispatch_standbys` is what carries
        // its intent, and nothing here called it.
        self.tell_holders(project, service, Holding::AsPlaced).await;
        self.dispatch_standbys(service).await;

        // Under the lock a deployment holds, or one in flight starts its
        // container after this took down what was there — which is how
        // node-l1 went on running `nubo-testing` after node-0 stopped it.
        // Not waited for when a deployment has it: a pull can take minutes,
        // and whoever asked is a button or another node's errand.
        use wabot::async_jobs::Locker;
        let Some(_free) = deploy_lock().try_acquire(&service.id).await else {
            tracing::info!(service = %service.slug, "stopping once the deployment in flight lets go");
            let deployer = self.clone();
            let (project, service) = (project.clone(), service.clone());
            tokio::spawn(async move {
                let _held = deploy_lock().acquire(&service.id).await;
                // Started again while this waited is a later decision than
                // the stop, and it stands.
                if !matches!(deployer.not_wanted(&service).await, Ok(true)) {
                    return;
                }
                match deployer.stop_here(&project, &service).await {
                    Ok(()) => {
                        tracing::info!(service = %service.slug, "stopped after its deployment")
                    }
                    Err(error) => {
                        tracing::warn!(service = %service.slug, %error, "stopping after its deployment")
                    }
                }
            });
            return Ok(());
        };
        self.stop_here(project, service).await?;
        tracing::info!(service = %service.slug, project = %project.slug, "stopped");
        Ok(())
    }

    /// Take down the copies that run on **this** machine.
    ///
    /// The half of a stop that has nothing to say to anybody else, split
    /// out because a deletion needs it and must not send a stop's
    /// instruction on the way: "stop and keep it" is the opposite of what
    /// a deletion means.
    async fn stop_here(&self, project: &Project, service: &Service) -> DeployResult<()> {
        let client = Containerd::connect().await?;
        let net = self.network_of(project).await;

        for replica in self.mine(service).await? {
            let id = replica.container_id(&project.slug, &service.slug);
            containers::stop(&client, &id, STOP_GRACE).await?;
            containers::remove(&client, &id).await?;

            if let Some(net) = &net {
                network::detach(net, &id).await;
            }
            replicas::set_address(&self.database, &replica.id, None).await?;
            replicas::set_last_error(&self.database, &replica.id, None).await?;
        }
        self.sync_routes().await;
        Ok(())
    }

    /// Remove everything a deleted service leaves behind.
    ///
    /// Best effort by design: the row is going either way, and a
    /// container we could not reach must not keep the operator from
    /// deleting the service they asked to delete. What it must not do
    /// is fail *silently* — hence the logs.
    ///
    /// **The withdrawal goes first, and it is not a stop.** It is built
    /// from the rows, so it has to leave before they do — and a deletion
    /// is the one case with no convergent fallback: after the rows are
    /// gone there is nothing here to recompute from, so a copy this never
    /// reached would run on somewhere else with nobody left to contradict
    /// it. Every other instruction in this file gets a second chance at
    /// the next boot. This one does not.
    ///
    /// **And it holds the service's lock until its caller lets go**, which
    /// is once the rows are gone. Without it the watch saw a copy stopping
    /// with its address still set and started it again a second before its
    /// rows went, leaving a container nothing claims — on the VM node on
    /// 2026-11-20. Waited for, unlike a stop: a deployment in flight would
    /// otherwise start a container after this removed what was there.
    pub async fn tear_down(&self, project: &Project, service: &Service) -> TornDown {
        let held = {
            use wabot::async_jobs::Locker;
            deploy_lock().acquire(&service.id).await
        };
        self.tell_holders(project, service, Holding::LetGo).await;
        if let Err(error) = crate::infra::deploy::standbys::withdraw(
            &self.database,
            service,
            self.primary_overlay(service).await.ok().flatten(),
            crate::infra::node::settings::domain(&self.database).await,
        )
        .await
        {
            tracing::warn!(service = %service.slug, %error, "letting go of a standby elsewhere");
        }
        if let Err(error) = crate::infra::deploy::stores::withdraw(&self.database, service).await {
            tracing::warn!(service = %service.slug, %error, "letting go of a store elsewhere");
        }

        if let Err(error) = self.stop_here(project, service).await {
            tracing::warn!(service = %service.slug, %error, "tearing down");
        }
        TornDown { _held: held }
    }

    /// A memory reading for this node, with the containers named.
    ///
    /// The container pids come from containerd rather than from the
    /// process table: a pid alone cannot say which service it is, and
    /// the console's whole point here is attribution.
    /// What each service said its logs may keep, keyed by the container
    /// id its copies are named after.
    ///
    /// Only the services that chose one: an absent key is the default,
    /// which is a count of generations rather than a number of bytes, and
    /// writing a byte figure here for everybody would turn a default into
    /// a stored decision.
    pub async fn log_budgets(&self) -> std::collections::BTreeMap<String, u64> {
        let mut budgets = std::collections::BTreeMap::new();
        let projects = crate::infra::repositories::projects::all(&self.database)
            .await
            .unwrap_or_default();
        for project in projects {
            let found = services::all(&self.database, Some(&project.id))
                .await
                .unwrap_or_default();
            for service in found {
                if let Some(budget) = service.log_budget {
                    budgets.insert(service.container_id(&project.slug), budget);
                }
            }
        }
        budgets
    }

    pub async fn memory(&self) -> crate::infra::node::memory::Snapshot {
        let mut pids = std::collections::BTreeMap::new();

        if let Ok(client) = Containerd::connect().await {
            let services = services::all(&self.database, None)
                .await
                .unwrap_or_default();
            let projects = crate::infra::repositories::projects::all(&self.database)
                .await
                .unwrap_or_default();

            // Every **replica**, not every service.
            //
            // This asked for `service.container_id`, which is slot 1's —
            // so a service with copies in slots 2 and 3 had one of them
            // counted and the memory page reported less than the machine
            // was using. Found on the test node, where a three-copy
            // service and a two-copy database contributed one container
            // each.
            for service in services {
                let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                    continue;
                };
                for replica in replicas::of_service(&self.database, &service.id)
                    .await
                    .unwrap_or_default()
                {
                    if !replica.is_here() || replica.evicted() {
                        continue;
                    }
                    let id = replica.container_id(&project.slug, &service.slug);
                    if let Ok(Some(status)) = containers::status(&client, &id).await {
                        if status.running() {
                            pids.insert(id, status.pid);
                        }
                    }
                }
            }
        }

        crate::infra::node::memory::read(&pids)
    }

    /// Which cgroup each running container is in, by container id.
    ///
    /// For the CPU reading, which needs `cpu.stat` and therefore the path
    /// rather than the pid. Read from `/proc/<pid>/cgroup` because that is
    /// the one source that cannot disagree with where the process actually
    /// is — a path built from the container id would be guessing at the
    /// runtime's naming, and crun's differs from runc's.
    pub async fn cgroups(&self) -> std::collections::BTreeMap<String, String> {
        let mut paths = std::collections::BTreeMap::new();
        let Ok(client) = Containerd::connect().await else {
            return paths;
        };
        let services = services::all(&self.database, None)
            .await
            .unwrap_or_default();
        let projects = crate::infra::repositories::projects::all(&self.database)
            .await
            .unwrap_or_default();

        for service in services {
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };
            for replica in replicas::of_service(&self.database, &service.id)
                .await
                .unwrap_or_default()
            {
                if !replica.is_here() || replica.evicted() {
                    continue;
                }
                let id = replica.container_id(&project.slug, &service.slug);
                if let Ok(Some(status)) = containers::status(&client, &id).await {
                    if !status.running() {
                        continue;
                    }
                    if let Some(path) = cgroup_of(status.pid) {
                        paths.insert(id, path);
                    }
                }
            }
        }
        paths
    }

    /// What containerd says about one copy right now.
    pub async fn observe(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
    ) -> Observed {
        let client = match Containerd::connect().await {
            Ok(client) => client,
            Err(error) => return Observed::Unknown(error.to_string()),
        };

        let id = replica.container_id(&project.slug, &service.slug);
        match containers::status(&client, &id).await {
            Ok(Some(status)) if status.running() => Observed::Running {
                pid: status.pid,
                address: replica.address.clone(),
            },
            Ok(Some(TaskStatus { exit_code, .. })) => Observed::Stopped { exit_code },
            Ok(None) => Observed::Absent,
            Err(error) => Observed::Unknown(error.to_string()),
        }
    }

    /// The rows, with the address taken off every copy here whose task
    /// containerd says is not running.
    ///
    /// The column means "while it is up", and nothing clears it when a
    /// container exits on its own — so a copy that had exited read
    /// `Running` with its old address beside a header saying `Exited 0`.
    /// Found on a VM node. A copy for this page only, not a write: a
    /// deployment between its attach and its start would otherwise lose
    /// the address it had just recorded.
    pub async fn as_observed(
        &self,
        project: &Project,
        service: &Service,
        mut replicas: Vec<Replica>,
    ) -> Vec<Replica> {
        for replica in replicas.iter_mut() {
            if !replica.is_here() || replica.evicted() || replica.address.is_none() {
                continue;
            }
            if matches!(
                self.observe(project, service, replica).await,
                Observed::Stopped { .. } | Observed::Absent
            ) {
                replica.address = None;
            }
        }
        replicas
    }

    /// What containerd says about the copy of this service that runs
    /// here, when one does.
    ///
    /// For a page that shows a service as one thing, which every page
    /// still does — the replicas each get their own line when the
    /// service page learns to place them. A service with nothing here
    /// reads as absent, which is true: there is no container on this
    /// node to ask about.
    pub async fn observe_service(&self, project: &Project, service: &Service) -> Observed {
        match self.mine(service).await {
            Ok(mine) => match mine.first() {
                Some(replica) => self.observe(project, service, replica).await,
                None => Observed::Absent,
            },
            Err(error) => Observed::Unknown(error.to_string()),
        }
    }

    /// Bring the node's containers in line with its rows.
    ///
    /// Runs at startup. Only ever *starts* things: a container running
    /// that no row claims is left alone, because deleting something the
    /// node does not understand is how a reconciler destroys data.
    ///
    /// **Left alone, and not reported** — this said "and reported", and
    /// nothing does. The files it writes beside one surface as storage
    /// nothing claims, named by container; the running process itself is
    /// on no page. Found on a VM node restored from an older backup, with
    /// two containers from after it still running.
    pub async fn reconcile(&self) -> DeployResult<usize> {
        let services = services::all(&self.database, None).await?;
        let projects = crate::infra::repositories::projects::all(&self.database).await?;
        // What should be up *here*, whoever placed it — a replica on
        // another node is not this one's to start, and an evicted one
        // is not either.
        let mine = replicas::here(&self.database).await?;
        let mut started = 0;

        self.adopt_archives(&services, &projects, &mine).await;

        for replica in mine {
            let Some(service) = services.iter().find(|s| s.id == replica.service_id) else {
                continue;
            };
            if service.desired_state != DesiredState::Running {
                continue;
            }
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };

            match self.observe(project, service, &replica).await {
                // Running is not the same as running *as the rows say*.
                // A container is created with the ports it was given
                // written on it, and this is the one thing that asks
                // whether they are still the ports the rows ask for —
                // until now a published port that had been added,
                // removed or moved since the container started stayed
                // that way until something else happened to redeploy.
                Observed::Running { .. } => {
                    match self.started_as_asked(project, service, &replica).await {
                        true => {}
                        false => {
                            tracing::info!(
                                service = %service.slug,
                                slot = replica.slot,
                                "reconciling: it was started with something the rows no longer say"
                            );
                            if self.restore(project, service).await {
                                started += 1;
                            }
                        }
                    }
                }
                Observed::Unknown(error) => {
                    // Reconciling against a runtime that cannot answer
                    // would redeploy everything on the node because
                    // the socket was busy for a moment.
                    tracing::warn!(service = %service.slug, %error, "skipped: cannot ask containerd");
                }
                Observed::Absent | Observed::Stopped { .. } => {
                    tracing::info!(
                        service = %service.slug,
                        slot = replica.slot,
                        "reconciling: should be running"
                    );
                    if self.restore(project, service).await {
                        started += 1;
                    }
                }
            }
        }

        // And the copies this node no longer agrees to run, for the same
        // reason and by the same rule: the grant is the more recent
        // decision, and nothing else will come and act on it.
        self.evict_ungranted().await;

        // **What every node was told to answer for, recomputed here.**
        // `tell_edges` hangs off a deployment, and a boot where nothing
        // needed restoring deploys nothing — so a node whose containers
        // were all already running told nobody anything, which is exactly
        // the state a restart leaves. Measured on a node: the instruction
        // was refused for a missing grant, the grant was fixed, the node
        // was restarted, and nothing was sent because nothing was
        // deployed.
        //
        // `queue_if_changed` makes this quiet on the many boots where
        // there is nothing new to say. It is the same lesson the standby
        // errands learned: reconciliation asks about the thing, not about
        // whether it happened to do some work first.
        if let Ok(services) = services::all(&self.database, None).await {
            for service in services.iter().filter(|service| service.is_ours()) {
                self.tell_edges(service).await;
            }
        }

        // And what this node agreed to do for the nodes it enrolled. The
        // other direction of the same rule: `evict_ungranted` above drops
        // what this node no longer consents to run, and this restores what
        // it consented to and never wrote down — see `honour_offers`.
        match crate::infra::network::honour_offers(&self.database).await {
            Ok(0) => {}
            Ok(written) => tracing::info!(nodes = written, "recorded grants this node had offered"),
            Err(error) => tracing::warn!(%error, "could not record what this node offered"),
        }

        // And what every node was asked to be *running*. Same lesson as
        // `tell_edges` above and the standby errands below: the
        // instruction is derived from a column, and until something
        // recomputes it a node that was unreachable when somebody pressed
        // the button is a node nobody ever asked again. Free when every
        // node is already where it should be.
        match crate::infra::network::dispatch_versions(&self.database).await {
            Ok(0) => {}
            Ok(queued) => tracing::info!(queued, "asked nodes to catch up"),
            Err(error) => tracing::warn!(%error, "could not ask a node to catch up"),
        }

        // Names held for a node this one no longer serves, before the
        // routes are built rather than after: the point is that the
        // table the listener reads comes up without them.
        match crate::infra::network::release_ungranted(&self.database).await {
            Ok(released) if !released.is_empty() => {
                tracing::info!(names = released.join(", "), "released names");
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "could not release the names held for others"),
        }

        // The names still held for others, from what each owner last
        // said: a node that has just been updated reads here the fields
        // its older version read past.
        names::converge_kept(&self.database).await;

        // Always, not only when something started: a node whose
        // containers all survived still needs its routes built, and
        // the control-plane rows are written here too.
        self.sync_routes().await;

        // And what the nodes holding standbys were told, for the same
        // reason. That errand is *derived* — from the primary's overlay
        // port, from this node's domain, from what the payload has room
        // to say — and until now nothing recomputed it except a
        // deployment. So a domain set after the fact, or a field added
        // by an upgrade, reached nobody: the copy went on answering to
        // a name built from the wrong domain, on a node that had no way
        // to learn better. Measured, on Alpine, after this very field
        // was added.
        //
        // `queue_if_changed` makes the pass free when the answer is the
        // same, which it is on almost every boot.
        for service in &services {
            self.dispatch_standbys(service).await;
            // The same pass for plain copies. A node that was unreachable
            // when somebody pressed stop is told here instead — `stop`
            // reaches a node that answers, and this reaches the one that
            // did not, which between them is the only way an instruction
            // arrives at a machine that was off.
            if let Some(project) = projects.iter().find(|p| p.id == service.project_id) {
                self.tell_holders(project, service, Holding::AsPlaced).await;
            }
        }

        if started > 0 {
            tracing::info!(started, "reconciled");
        }
        Ok(started)
    }

    /// Start again every copy here that stopped on its own, each when its
    /// wait is over. `reconcile` is the boot's one pass; this is every pass
    /// after it, and it is also what catches a copy the boot skipped
    /// because containerd was not answering yet — measured on the VM node.
    pub async fn watch(&self, restarts: &mut restarts::Restarts) -> usize {
        let (Ok(services), Ok(projects), Ok(mine)) = (
            services::all(&self.database, None).await,
            crate::infra::repositories::projects::all(&self.database).await,
            replicas::here(&self.database).await,
        ) else {
            return 0;
        };
        let mut started = 0;
        let oom = restarts.killed_for_memory(
            crate::infra::runtime::guard::read().map(|reading| reading.processes_killed),
        );

        for replica in mine {
            let Some(service) = services.iter().find(|s| s.id == replica.service_id) else {
                continue;
            };
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };
            if service.desired_state != DesiredState::Running || service.awaiting_push() {
                restarts.forget(&replica.id);
                continue;
            }
            // A deployment holding the service is removing and creating its
            // containers, and what it leaves for a moment is not a stop.
            // Held until the copy is started again, and the row read again
            // under it: the list above is from before a teardown that may
            // have finished since.
            let _free = {
                use wabot::async_jobs::Locker;
                let Some(free) = deploy_lock().try_acquire(&service.id).await else {
                    continue;
                };
                free
            };
            let replica = match replicas::find(&self.database, &replica.id).await {
                Ok(Some(replica)) if replica.is_here() && !replica.evicted() => replica,
                _ => {
                    restarts.forget(&replica.id);
                    continue;
                }
            };
            let observed = self.observe(project, service, &replica).await;
            let running = match &observed {
                Observed::Running { .. } => Some(true),
                Observed::Unknown(_) => None,
                Observed::Absent | Observed::Stopped { .. } => Some(false),
            };
            let attempt = match restarts.decide(
                &replica.id,
                running,
                replica.address.is_some(),
                std::time::Instant::now(),
            ) {
                restarts::Verdict::Restart { attempt } => attempt,
                restarts::Verdict::Settled => {
                    if replica
                        .last_error
                        .as_deref()
                        .is_some_and(crate::domain::policies::restarts::is_note)
                    {
                        if let Err(error) =
                            replicas::set_last_error(&self.database, &replica.id, None).await
                        {
                            tracing::warn!(%error, "could not clear why a copy was started again");
                        }
                    }
                    continue;
                }
                restarts::Verdict::Leave => continue,
            };

            let id = replica.container_id(&project.slug, &service.slug);
            let exit = match observed {
                Observed::Stopped { exit_code } => Some(exit_code),
                _ => None,
            };
            let how = match exit {
                Some(exit_code) => format!("it stopped with exit {exit_code}"),
                None => "it was not running".to_string(),
            };
            let said = logs::last_words(&self.config.node.data_dir, &id);
            let at = time::OffsetDateTime::now_utc();
            {
                use crate::domain::entities::service_event::EventKind;
                use crate::infra::repositories::service_events::{self, Happened};
                let killed = oom && exit == Some(137);
                let recorded = service_events::record(
                    &self.database,
                    Happened {
                        container: Some(&id),
                        code: exit.map(i64::from),
                        detail: match killed {
                            true => None,
                            false => said.as_deref(),
                        },
                        ..Happened::now(
                            &service.id,
                            match killed {
                                true => EventKind::OomKilled,
                                false => EventKind::Crashed,
                            },
                        )
                    },
                )
                .await;
                if let Err(error) = recorded {
                    tracing::warn!(%error, "could not record that a copy stopped");
                }
            }
            tracing::warn!(service = %service.slug, slot = replica.slot, attempt, %how,
                "starting a copy again");
            if self.restart_copy(project, service, &replica).await {
                started += 1;
                let when = format!("{:02}:{:02} UTC", at.hour(), at.minute());
                let note =
                    crate::domain::policies::restarts::note(&when, attempt, &how, said.as_deref());
                if let Err(error) =
                    replicas::set_last_error(&self.database, &replica.id, Some(&note)).await
                {
                    tracing::warn!(%error, "could not record why a copy was started again");
                }
            }
        }
        started
    }

    /// Move every archive still named after a container to its service.
    ///
    /// Before anything is started, so a copy this pass starts mounts the
    /// archive where it now is, and on every pass because it asks the
    /// disk rather than remembering it did it.
    async fn adopt_archives(&self, services: &[Service], projects: &[Project], mine: &[Replica]) {
        for replica in mine {
            let Some(service) = services
                .iter()
                .find(|service| service.id == replica.service_id)
                .filter(|service| service.kind == crate::domain::entities::service::Kind::Postgres)
            else {
                continue;
            };
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };
            let Ok(Some(created_at)) = databases::created_at(&self.database, &service.id).await
            else {
                continue;
            };
            database::adopt_archive(
                &self.config.node.data_dir,
                &replica.container_id(&project.slug, &service.slug),
                &service.id,
                created_at,
            );
        }
    }

    /// One copy, from the image its service last deployed, and what a
    /// deployment does after it: the routes, and where the standbys dial.
    /// Under the service's lock, which the watch already holds.
    async fn restart_copy(&self, project: &Project, service: &Service, replica: &Replica) -> bool {
        let pinned = self.released(service).await;
        let said = match self.instruction_here(project, &pinned).await {
            Ok(said) => said,
            Err(error) => {
                tracing::warn!(service = %service.slug, %error, "could not build its instruction");
                return false;
            }
        };
        let wanted = match &said {
            Some(said) => said.service(&pinned),
            None => pinned,
        };
        let outcome = self
            .deploy_one(project, &wanted, replica, said.as_ref())
            .await;
        self.sync_routes().await;
        self.dispatch_standbys(service).await;
        outcome.is_ok()
    }

    /// Tell the nodes holding standbys where this database's primary
    /// answers.
    ///
    /// Reads the address the same way a standby *here* would: the
    /// primary's overlay port on this node. Nothing is sent while there
    /// is no address — a standby with nowhere to follow would come up
    /// as a primary of its own.
    /// The same, telling nodes that have just lost their last copy.
    ///
    /// Separate entry point rather than a default, because the set is only
    /// knowable by the caller that made the change: after the rows move,
    /// nothing points at the node that lost one.
    pub async fn dispatch_standbys_including(
        &self,
        service: &Service,
        also: &std::collections::BTreeSet<String>,
    ) {
        self.standbys(service, also).await;
    }

    /// A primary held on another node said something new — the port it
    /// answers on, most of all, which nothing here could know before it
    /// deployed there.
    ///
    /// The standbys elsewhere are told where to follow, and the id of a
    /// service with a standby here that could not start without it comes
    /// back, for the caller to queue its deployment: a deployment that
    /// failed is not one `watch` starts again.
    pub async fn primary_reported(
        &self,
        node: &str,
        state: &crate::infra::network::api::ReplicaState,
    ) -> Option<String> {
        let project = crate::infra::repositories::projects::all(&self.database)
            .await
            .ok()?
            .into_iter()
            .find(|project| project.name == state.project)?;
        let service = services::in_project(
            &self.database,
            &project.id,
            crate::domain::values::slug::Slug::of(&state.service).as_str(),
        )
        .await
        .ok()??;
        let row = databases::of_service(&self.database, &service.id)
            .await
            .ok()??;
        let placements = replicas::of_service(&self.database, &service.id)
            .await
            .ok()?;
        let held_there = placements.iter().any(|replica| {
            replica.slot == row.primary_slot && replica.node_id.as_deref() == Some(node)
        });
        if state.slot != row.primary_slot || !held_there {
            return None;
        }
        self.dispatch_standbys(&service).await;
        placements
            .iter()
            .any(|replica| {
                replica.is_here()
                    && replica.slot != row.primary_slot
                    && !replica.evicted()
                    && replica.address.is_none()
            })
            .then(|| service.id.clone())
    }

    async fn dispatch_standbys(&self, service: &Service) {
        self.standbys(service, &Default::default()).await;
    }

    /// Carry every port this node publishes whose copy runs on another
    /// node to where it runs: a database's primary, and an ordinary
    /// service placed elsewhere. See `forwards`.
    pub async fn forward_published(&self) {
        let wanted = match self.forwards_wanted().await {
            Ok(wanted) => wanted,
            Err(error) => {
                tracing::warn!(%error, "could not read which published ports to forward");
                return;
            }
        };
        for (port, reason) in forwards::forwards().converge(&wanted).await {
            tracing::warn!(port, %reason, "could not open a port published here");
        }
    }

    async fn forwards_wanted(
        &self,
    ) -> DeployResult<std::collections::BTreeMap<u16, std::net::SocketAddr>> {
        let mut wanted = std::collections::BTreeMap::new();
        for service in services::all(&self.database, None).await? {
            for port in self.published(&service).await? {
                if let publish::Target::Elsewhere(target) = port.target {
                    wanted.insert(port.host_port, target);
                }
            }
        }
        Ok(wanted)
    }

    /// Tell every node holding a primary for this one what it holds, again.
    ///
    /// What that node presents is decided here — the name, whether it is
    /// published, the certificate — and the certificate renews here with
    /// nothing else happening to the database, so nothing else would send
    /// it. `queue_if_changed` makes a pass that changes nothing free.
    pub async fn dispatch_held_elsewhere(&self) {
        let Ok(services) = services::all(&self.database, None).await else {
            return;
        };
        for service in services {
            if !service.is_ours() {
                continue;
            }
            if service.kind.is_store() {
                if crate::infra::deploy::stores::held_elsewhere(&self.database, &service.id)
                    .await
                    .is_some()
                {
                    self.dispatch_standbys(&service).await;
                }
                continue;
            }
            if !service.kind.is_database() {
                continue;
            }
            if let Ok(Some(_)) = databases::primary_elsewhere(&self.database, &service.id).await {
                self.dispatch_standbys(&service).await;
            }
        }
    }

    async fn standbys(&self, service: &Service, also: &std::collections::BTreeSet<String>) {
        if service.kind.is_store() && service.is_ours() {
            if let Err(error) =
                crate::infra::deploy::stores::dispatch(&self.database, service, also).await
            {
                tracing::warn!(service = %service.slug, %error, "could not tell a node to keep a store");
            }
            return;
        }
        if !service.kind.is_database() || !service.is_ours() {
            return;
        }
        let primary = match self.primary_overlay(service).await {
            Ok(primary) => primary,
            Err(error) => {
                tracing::warn!(service = %service.slug, %error, "could not read the primary");
                return;
            }
        };
        let domain = crate::infra::node::settings::domain(&self.database).await;
        if let Err(error) =
            crate::infra::deploy::standbys::dispatch(&self.database, service, primary, domain, also)
                .await
        {
            tracing::warn!(service = %service.slug, %error, "could not tell a node to hold a copy");
        }
    }

    /// Throw off what this node no longer agrees to run.
    ///
    /// **Because stopping a copy needs the same permission as placing
    /// one.** That is the right rule — the same consent both ways, so an
    /// authority cannot reach into a machine that has shut the door on
    /// it — and it leaves exactly one hole: a node that revokes `host`
    /// can no longer be told to stop what it is running, so without this
    /// those containers would run for ever. Which is the phase 8 lesson
    /// again: the withdrawing errand arrives only if the other node is
    /// still there, still knows and still reaches this one, and a node
    /// revoking a grant is often doing it because one of those stopped
    /// being true.
    ///
    /// So it is local and convergent, at boot, asking only about now —
    /// the shape `network::release_ungranted` already has for names.
    ///
    /// **Evicted, not stopped.** Somebody did throw this out; the row is
    /// the tombstone that says so, and the next report tells the node
    /// that placed it to stop asking. A copy merely stopped would be
    /// started again by whoever placed it, which is the argument all over
    /// again with extra steps.
    async fn evict_ungranted(&self) {
        let (services, projects) = match (
            services::all(&self.database, None).await,
            crate::infra::repositories::projects::all(&self.database).await,
        ) {
            (Ok(services), Ok(projects)) => (services, projects),
            _ => {
                tracing::warn!("could not read what this node is running for others");
                return;
            }
        };

        for service in services.iter().filter(|service| !service.is_ours()) {
            let Some(authority) = &service.origin_node_id else {
                continue;
            };
            // Holding somebody's data and running somebody's container
            // are different favours, and each is withdrawn on its own.
            let needed = match service.kind.is_managed() {
                true => crate::domain::values::capability::Capability::Store,
                false => crate::domain::values::capability::Capability::Host,
            };
            // Read through what this node provides *now*, so a switch
            // turned off withdraws what was granted of it — the switch is
            // the more recent decision.
            if crate::infra::network::capability::granted_to(&self.database, authority)
                .await
                .contains(&needed)
            {
                continue;
            }
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };
            let Ok(mine) = self.mine(service).await else {
                continue;
            };

            for replica in mine {
                if let Err(error) = self.stop_replica(project, service, &replica).await {
                    // Said out loud and then evicted anyway: the row has
                    // to stop claiming a copy this node is refusing to
                    // run, whether or not the container could be reached.
                    tracing::warn!(service = %service.slug, %error, "could not stop a copy");
                }
                let _ = replicas::set_last_error(
                    &self.database,
                    &replica.id,
                    Some("this node no longer agrees to run it"),
                )
                .await;
                if let Err(error) = replicas::evict(&self.database, &replica.id).await {
                    tracing::warn!(service = %service.slug, %error, "could not evict a copy");
                    continue;
                }
                tracing::info!(
                    service = %service.slug,
                    slot = replica.slot,
                    authority = %authority,
                    capability = needed.name(),
                    "threw off a copy this node no longer agrees to run"
                );
            }
        }
    }

    /// Tell every node holding a copy what to run for this service, and
    /// whether it is meant to be running at all.
    ///
    /// [`Holding::LetGo`] is the other instruction: nothing, which the far
    /// node reads as "this service is not yours to run any more" — it stops
    /// what it holds and deletes its own rows. That is right for a deletion
    /// and would be data loss for a stop, which is why the two are a named
    /// argument rather than an empty vector somebody passes by accident.
    ///
    /// **A stop has to travel.** `stop` took down the copies here and said
    /// nothing to the machines running the others, so a service the
    /// console showed as stopped went on serving traffic somewhere else.
    /// Found by Jorge on the test nodes, and it is the same shape as every
    /// other bug this network has had: derived state that nothing
    /// recomputes when the thing it derives from changes.
    ///
    /// Derived and queued only when it differs, like `dispatch_standbys` —
    /// so the pass costs nothing on the boots where nothing moved, and a
    /// node that was unreachable when somebody pressed stop is told the
    /// next time it is asked.
    ///
    /// A managed database is **not** dispatched here. What a standby needs
    /// is not what a container needs, and a `host` errand would recreate
    /// it as a plain container without its volume or its engine
    /// arguments; those travel on `Kind::Database`, which carries the same
    /// intent for the same reason.
    /// The same, telling a node that holds nothing of this service.
    ///
    /// Take a node out of service and move what this one put there.
    ///
    /// **The operation every upgrade and every hardware failure needs**,
    /// and worth more than any placement heuristic — `docs/roadmap.md`
    /// §6 put it ahead of cleverness for that reason.
    ///
    /// Four things about how it behaves, and each is a decision:
    ///
    /// - **Only this node's own services.** A copy there that arrived on
    ///   somebody else's errand is not this node's to move; its owner
    ///   decides. What the operator of a machine can always do about
    ///   work they did not ask for is throw it off, and that is
    ///   `evict_ungranted` and the eviction button, not this.
    /// - **Convergent, not atomic.** The mark goes down first, so a
    ///   placement racing this lands somewhere else; and the far node
    ///   stops only when it next collects, which for a machine that is
    ///   down is whenever it comes back. The count that comes back is
    ///   rows moved here, never containers stopped there.
    /// - **A primary is refused, and the drain still runs.** Promotion
    ///   is deliberately manual — a node that decides on its own that a
    ///   machine it cannot reach is dead decides it during a partition
    ///   too — so slot 1 of a database is named rather than moved, and
    ///   the rest of the machine empties around it.
    /// - **Nowhere to go is refused per copy, not for the drain.** One
    ///   service with no room anywhere must not strand the twelve that
    ///   had somewhere to be.
    pub async fn drain(&self, node_id: &str) -> Drained {
        let mut drained = Drained::default();
        // Marked before anything moves, so the planner cannot hand a
        // copy back to the machine being emptied — which is how a drain
        // ends up chasing itself.
        if let Err(error) = crate::infra::network::set_draining(&self.database, node_id, true).await
        {
            drained.refused.push(format!("could not mark it: {error}"));
            return drained;
        }

        let (Ok(services), Ok(projects), Ok(elsewhere)) = (
            services::all(&self.database, None).await,
            crate::infra::repositories::projects::all(&self.database).await,
            replicas::elsewhere(&self.database).await,
        ) else {
            drained
                .refused
                .push("could not read what it is holding".into());
            return drained;
        };

        for service in services.iter().filter(|service| service.is_ours()) {
            let held: Vec<&crate::domain::entities::replica::Replica> = elsewhere
                .iter()
                .filter(|replica| replica.service_id == service.id)
                .filter(|replica| replica.node_id.as_deref() == Some(node_id))
                .collect();
            if held.is_empty() {
                continue;
            }
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };

            // What the engine says accepts writes, when this is one.
            let primary =
                crate::infra::repositories::databases::of_service(&self.database, &service.id)
                    .await
                    .ok()
                    .flatten()
                    .map(|row| row.primary_slot);

            let keeps = self.keeps_volumes(service).await;

            let mut moved_any = false;
            for replica in held {
                if primary == Some(replica.slot) {
                    drained.refused.push(format!(
                        "{}: slot {} accepts writes — promote another copy first",
                        service.slug, replica.slot
                    ));
                    continue;
                }
                if keeps {
                    drained.refused.push(format!(
                        "{}: slot {} keeps a volume there, and nothing carries it to another node",
                        service.slug, replica.slot
                    ));
                    continue;
                }
                let candidates = self.candidates(service).await;
                let want = planner::Want {
                    memory: service.memory_limit,
                    // A database's copies exist to be on different
                    // machines; a web service's exist to be more of it.
                    spread_required: service.kind.is_managed(),
                };
                match planner::choose(&candidates, want) {
                    planner::Choice::Chosen { node, why } => {
                        let note = format!("moved off {node_id}: {why}");
                        if replicas::move_to_by(
                            &self.database,
                            &replica.id,
                            node.as_deref(),
                            crate::domain::entities::replica::Placed::Planner,
                            Some(&note),
                        )
                        .await
                        .is_err()
                        {
                            drained.refused.push(format!(
                                "{}: slot {} could not be moved",
                                service.slug, replica.slot
                            ));
                            continue;
                        }
                        drained.moved += 1;
                        moved_any = true;
                    }
                    planner::Choice::Nowhere(reason) => drained.refused.push(format!(
                        "{}: slot {} — {reason}",
                        service.slug, replica.slot
                    )),
                }
            }

            if moved_any {
                // Including the node being emptied, which now holds
                // nothing for this service and is therefore not in the
                // set built from the rows — the one that most needs
                // telling.
                let also = std::collections::BTreeSet::from([node_id.to_string()]);
                self.placed(project, service, &also).await;
            }
        }
        drained
    }

    /// Say where a service's copies are now: to every node that holds one
    /// or has just lost its last, and to this one.
    ///
    /// One call for whatever changed the rows. The form and the drain each
    /// decided for themselves what a copy here needs and what a copy
    /// elsewhere does, and the drain left out the first: a copy it brought
    /// to this node was not started until the next deployment or boot.
    pub async fn placed(
        &self,
        project: &Project,
        service: &Service,
        touched: &std::collections::BTreeSet<String>,
    ) {
        self.tell_holders_including(project, service, touched).await;
        self.dispatch_standbys_including(service, touched).await;
        if let Err(error) = self.tell_directory(project).await {
            tracing::warn!(project = %project.slug, %error, "could not tell the nodes where this project runs");
        }

        let here = self.mine(service).await.is_ok_and(|mine| !mine.is_empty());
        if let (true, Some(jobs)) = (here, &self.jobs) {
            let command = jobs::DeployService::new(&service.id, None);
            if let Err(error) = wabot::async_jobs::run_command(jobs, &command).await {
                tracing::error!(service = %service.slug, %error, "could not queue a deployment");
            }
        }

        // A service whose last copy just left this node has a name pointing
        // at a container that is gone, and no deployment to recompute it.
        self.tell_edges(service).await;
        self.sync_routes().await;
    }

    /// The set exists for one reason: `by_node` is built from the rows, so
    /// a node with no copy left is not in it — and it is the one that has
    /// to be told it runs none of this now.
    pub async fn tell_holders_including(
        &self,
        project: &Project,
        service: &Service,
        also: &std::collections::BTreeSet<String>,
    ) {
        self.holders(project, service, Holding::AsPlaced, also)
            .await;
    }

    /// Tell every node that answers for one of this service's names where
    /// its copies are now.
    ///
    /// **Beside `tell_holders`, and for the same reason.** A placement
    /// instruction is recomputed on every deployment and sent only when it
    /// changed; an edge instruction was queued by two console handlers and
    /// by nothing else, so it went stale the moment anything moved and was
    /// never sent at all when the row came from somewhere those two
    /// handlers do not run — which is what `ports::create` now does when a
    /// hostname points at another node.
    ///
    /// Found on Jorge's own network: a service on the private node with
    /// `nginx.node-1.tobaw.shop` pointing at the public one, the
    /// `service_edge` row written by the port form one millisecond after
    /// the port, and the public node never told. The name was stored,
    /// shown as served, and served by nobody — which is the fault that
    /// row exists to prevent, in the one direction it did not cover.
    ///
    /// `queue_if_changed` on `edge:{service}:{hostname}`, so a pass that
    /// says the same thing says nothing: the same rule the placement
    /// instruction follows, and the reason the console can call this for
    /// latency while every deployment calls it for convergence.
    pub async fn tell_edges(&self, service: &Service) {
        if !service.is_ours() {
            return;
        }
        let told = match names::said(&self.database, service).await {
            Ok(told) => told,
            Err(error) => {
                tracing::warn!(service = %service.slug, %error, "could not work out who answers for its names");
                return;
            }
        };
        // Who still lets this node ask, worked out once rather than per
        // row: the same rule the form that chose them applies, so the
        // picker and the dispatch cannot drift apart.
        let allowed: Vec<String> = crate::infra::network::edge_candidates(&self.database)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|node| node.id)
            .collect();

        for names::Told {
            hostname,
            node,
            here,
            edge,
        } in told
        {
            // This node's own is not an errand: `routing::sync` makes its
            // route from the same instruction.
            if here {
                continue;
            }
            // And a node that no longer lets this one ask gets none. The
            // row outlives the permission, and queueing against it
            // produces errands that node refuses for ever while this side
            // says the name is served.
            if !allowed.contains(&node) {
                tracing::debug!(
                    %node, %hostname,
                    "skipped: that node has not agreed to serve names for this one"
                );
                continue;
            }
            let upstreams = edge.upstreams.len();
            let payload = match serde_json::to_value(edge) {
                Ok(payload) => payload,
                Err(error) => {
                    tracing::warn!(%error, "could not build an edge instruction");
                    continue;
                }
            };

            match crate::infra::network::errand::queue_if_changed(
                &self.database,
                &node,
                crate::infra::network::errand::Kind::Edge,
                &format!("edge:{}:{hostname}", service.id),
                &payload,
            )
            .await
            {
                Ok(Some(_)) => tracing::info!(
                    service = %service.slug, %node, %hostname, upstreams,
                    "told a node what to answer for"
                ),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, %node, "could not queue an edge instruction")
                }
            }
            crate::infra::edge::acme::send_certificate(&self.database, &hostname, &node).await;
        }
    }

    /// A token for that node to pull this project's images with, unless
    /// the last one it was handed for this registry is already this
    /// project's.
    async fn credential_for(
        &self,
        project: &Project,
        node_id: &str,
        registry: &str,
    ) -> Option<String> {
        match crate::infra::network::errand::credential_last_sent(&self.database, node_id, registry)
            .await
        {
            Ok(Some(last)) if last == project.name => return None,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, node = %node_id, "could not read which credential that node holds");
            }
        }
        match crate::infra::repositories::tokens::create(
            &self.database,
            &project.id,
            &crate::domain::entities::push_token::PushToken::name_for_node(node_id),
            None,
        )
        .await
        {
            Ok((_, secret)) => Some(secret),
            Err(error) => {
                tracing::warn!(%error, node = %node_id, "could not mint a credential for that node");
                None
            }
        }
    }

    async fn tell_holders(&self, project: &Project, service: &Service, holding: Holding) {
        self.holders(project, service, holding, &Default::default())
            .await;
        // Queued behind the placement, so a node given its first copy of a
        // project learns where the project may connect before that copy can
        // start, rather than on the next pass with the copy already out.
        if let Err(error) = self.tell_directory(project).await {
            tracing::warn!(project = %project.slug, %error, "could not tell the nodes where this project runs");
        }
        // The names, at the same moments and for the same reason: a
        // deployment is what assigns a copy's overlay port, so it is
        // exactly when the upstream list a far node was given goes stale.
        self.tell_edges(service).await;
    }

    /// What every node holding a copy of this service is told, this one
    /// included: everything but which copies, and what to pull them with.
    ///
    /// The one place that knows what a copy needs. `service` is already
    /// pointed at its release, so the image is a digest.
    async fn said(&self, project: &Project, service: &Service) -> DeployResult<errand::Host> {
        let ports = ports::of_service(&self.database, &service.id).await?;
        let kept = volumes::of_service(&self.database, &service.id).await?;
        // The intent comes from the row, never from the caller's copy of
        // it. `stop` writes the state and then calls this with the struct
        // it was handed, which still says `Running` — so the instruction
        // that travelled said "run it", and a stop reached the other node
        // as no change at all. The test below had quietly arranged the
        // fresh struct the code should have read for itself, which is how
        // it passed while the path was broken.
        //
        // The ceilings below come out of the same read and for the same
        // reason: the form that raises one writes the row and then asks
        // for this, so a struct captured before the write would send the
        // number the operator had just changed away from.
        let fresh = services::find(&self.database, &service.id)
            .await
            .ok()
            .flatten();
        let running = fresh
            .as_ref()
            .map_or(service.desired_state, |row| row.desired_state)
            == DesiredState::Running;
        let ceilings = fresh.as_ref().unwrap_or(service);
        let env = self.environment_of(ceilings).await?;
        Ok(errand::Host {
            project: project.name.clone(),
            service: service.name.clone(),
            image: service.image.clone(),
            // Empty for an image that names none. This node still runs it;
            // another has nowhere to pull it from, and is not told.
            registry: crate::domain::values::image_reference::ImageReference::parse(&service.image)
                .ok()
                .and_then(|reference| reference.host())
                .unwrap_or_default(),
            username: None,
            secret: None,
            env,
            port: ports
                .iter()
                .find(|port| port.hostname.is_some())
                .map(|port| port.container_port),
            ports: ports
                .iter()
                .filter(|port| port.reached_from_elsewhere())
                .map(|port| port.container_port)
                .collect(),
            slots: Vec::new(),
            running,
            memory_limit: ceilings.memory_limit,
            cpu_millicores: ceilings.cpu_millicores,
            disk_limit: ceilings.disk_limit,
            entrypoint: ceilings
                .entrypoint
                .as_ref()
                .map(|line| line.words().to_vec()),
            command: ceilings.command.as_ref().map(|line| line.words().to_vec()),
            volumes: kept.iter().map(errand::KeptVolume::from).collect(),
            log_timestamps: ceilings.log_timestamps,
            log_budget: ceilings.log_budget,
            afresh_since: services::afresh_at(&self.database, &service.id).await?,
        })
    }

    async fn holders(
        &self,
        project: &Project,
        service: &Service,
        holding: Holding,
        also: &std::collections::BTreeSet<String>,
    ) {
        if service.kind.is_managed() || !service.is_ours() {
            return;
        }
        // A digest, whoever called. The boot's reconcile and a stop hand
        // over the row, which names a tag, and a node told a tag runs
        // whatever it first pulled under that name.
        let released = self.released(service).await;
        let service = &released;
        let said = match self.said(project, service).await {
            Ok(said) => said,
            Err(error) => {
                tracing::warn!(%error, service = %service.slug, "could not build its instruction");
                return;
            }
        };
        // Nothing to pull it from is nothing another node can run.
        if said.registry.is_empty() {
            return;
        }
        let registry = said.registry.clone();
        let Ok(placements) = replicas::of_service(&self.database, &service.id).await else {
            tracing::warn!(service = %service.slug, "could not read who holds a copy");
            return;
        };

        // Which node holds which slots. One instruction per node, naming
        // every copy it holds: an errand *is* the whole of what that node
        // runs for this service, which is what lets a copy be taken away
        // and the far side find out.
        let mut by_node: std::collections::BTreeMap<String, Vec<u32>> = Default::default();
        // Nodes to tell even with nothing to give them, which is how one
        // learns that its last copy went home.
        for node_id in also {
            by_node.entry(node_id.clone()).or_default();
        }
        for replica in placements.iter().filter(|replica| !replica.evicted()) {
            if let Some(node_id) = &replica.node_id {
                by_node
                    .entry(node_id.clone())
                    .or_default()
                    .push(replica.slot);
            }
        }

        let running = said.running;
        let ours = crate::infra::registry::answers_as(&self.database, &registry).await;

        // Worked out once rather than per row, through the same function
        // the placement form offers nodes with — so what was offerable and
        // what is dispatchable cannot drift apart.
        let allowed: Vec<String> = crate::infra::network::candidates_for(
            &self.database,
            service.kind.placement_capability(),
        )
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|node| node.id)
        .collect();
        for (node_id, mut slots) in by_node {
            slots.sort_unstable();
            let (slots, running) = match holding {
                Holding::AsPlaced => (slots, running),
                // Nothing left to hold, and nothing to run while it is
                // being taken away.
                Holding::LetGo => (Vec::new(), false),
            };
            // A node that has taken `host` away is not sent this, and not
            // because the stop is unwelcome: it would refuse it. Stopping
            // needs the same permission as placing — the far side checks
            // it either way — and what a node no longer consents to run is
            // for that node to throw off, which it does at its own boot
            // without asking anybody. See `evict_ungranted`.
            if !allowed.contains(&node_id) {
                tracing::debug!(node = %node_id, "skipped: it no longer runs containers for us");
                continue;
            }

            let pulls = running && !slots.is_empty();
            let mut payload = match serde_json::to_value(crate::infra::network::errand::Host {
                slots,
                running,
                ..said.clone()
            }) {
                Ok(payload) => payload,
                Err(error) => {
                    tracing::warn!(%error, "could not build a placement instruction");
                    continue;
                }
            };

            let subject = format!("placement:{}", service.id);
            let kind = crate::infra::network::errand::Kind::Host;
            match crate::infra::network::errand::would_change(
                &self.database,
                &node_id,
                kind,
                &subject,
                &payload,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!(%error, node = %node_id, "could not queue a placement");
                    continue;
                }
            }

            // A credential only when the instruction is going out, and
            // only when that node would otherwise pull with somebody
            // else's. Derived instructions carried none, trusting the one
            // sent when the copy was placed — and a copy placed before its
            // service had an image was never sent one, so its first push
            // reached the far node as a 401. So did any copy whose node had
            // since been handed another project's token: it keeps one per
            // registry.
            if pulls && ours {
                if let Some(secret) = self.credential_for(project, &node_id, &registry).await {
                    payload["username"] = "errand".into();
                    payload["secret"] = secret.into();
                }
            }

            // Asked again inside the write. The question above is what
            // spares a token; this is what keeps two callers from both
            // finding nothing said and both saying it — a placement and the
            // deployment it queues do exactly that.
            match crate::infra::network::errand::queue_if_changed(
                &self.database,
                &node_id,
                kind,
                &subject,
                &payload,
            )
            .await
            {
                Ok(Some(_)) => tracing::info!(
                    service = %service.slug,
                    node = %node_id,
                    running,
                    letting_go = holding == Holding::LetGo,
                    "told a node what it holds for this service"
                ),
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, node = %node_id, "could not queue a placement")
                }
            }
        }
    }

    /// Where this database's primary can be reached **from another
    /// node**: the overlay address of the node holding it, and the port
    /// bound to it there.
    ///
    /// Never the container's own address. A bridge subnet is identical
    /// on every node, so a container address names a different container
    /// on each machine that reads it — the rule phase 7 already learned
    /// the hard way.
    ///
    /// `None` for a primary elsewhere until its node has reported the
    /// port, which came out of that node's own port space.
    async fn primary_overlay(&self, service: &Service) -> DeployResult<Option<(String, u16)>> {
        let Some(row) = databases::of_service(&self.database, &service.id).await? else {
            return Ok(None);
        };
        let Some(primary) = replicas::of_service(&self.database, &service.id)
            .await?
            .into_iter()
            .find(|replica| replica.slot == row.primary_slot)
        else {
            return Ok(None);
        };
        let overlay = match &primary.node_id {
            None => self.overlay_address().await,
            Some(node_id) => crate::infra::network::find(&self.database, node_id)
                .await
                .ok()
                .flatten()
                .and_then(|node| node.overlay_ip),
        };
        Ok(overlay.zip(primary.overlay_port))
    }

    /// Notice a renewed certificate and hand it to the servers running
    /// on it, without restarting them.
    ///
    /// Convergent, and it asks about the thing rather than about the
    /// history: for every managed copy here, is the certificate on its
    /// volume the one the store holds? A renewal is then just a
    /// difference, whether it came from ACME twelve hours ago or from a
    /// name that changed a minute ago.
    ///
    /// `SIGHUP`, not a redeployment. Postgres re-reads its TLS files on
    /// it, so a certificate that expires every ninety days does not cost
    /// an outage every ninety days.
    pub async fn refresh_certificates(&self) -> DeployResult<usize> {
        let client = Containerd::connect().await?;
        let data_dir = &self.config.node.data_dir;
        let projects = crate::infra::repositories::projects::all(&self.database).await?;
        let mut refreshed = 0;

        for service in services::all(&self.database, None).await? {
            if !service.kind.is_database() {
                continue;
            }
            let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
                continue;
            };
            let names = self.certificate_names(project, &service).await;
            let Some(primary) = names.first() else {
                continue;
            };
            // Read from **where the certificate came from** rather than
            // from the policy: `source` exists because the renewal loop
            // used to read `issuer` as a decision and silently replaced
            // anything it did not recognise. See `database_certificate`.
            //
            // Without this a self-signed database certificate simply
            // expired: nothing else on the node reissues one, because a
            // database's internal name is not a name the edge was asked
            // to serve.
            let stored = match database_certificate(&self.database, &names).await {
                Ok(stored) => stored,
                Err(error) => {
                    tracing::warn!(name = %primary, %error, "could not issue a certificate");
                    continue;
                }
            };

            for replica in replicas::of_service(&self.database, &service.id).await? {
                if !replica.is_here() || replica.evicted() {
                    continue;
                }
                // A stopped MySQL cannot be asked, and its next start hands
                // the certificate over anyway.
                if service.kind == Kind::Mysql && service.desired_state == DesiredState::Stopped {
                    continue;
                }
                let id = replica.container_id(&project.slug, &service.slug);
                let served = match service.kind {
                    Kind::Mysql => database::handed_over(data_dir, &id),
                    _ => database::tls_dir(data_dir, &id).join("server.crt"),
                };
                if std::fs::read_to_string(served).unwrap_or_default() == stored.cert_pem {
                    continue;
                }

                database::write_tls(data_dir, &id, &stored.cert_pem, &stored.key_pem)?;
                match self
                    .reload_certificate(&client, &service, &replica, &id)
                    .await
                {
                    Ok(()) => {
                        if service.kind == Kind::Mysql {
                            database::record_handed_over(data_dir, &id, &stored.cert_pem);
                        }
                        tracing::info!(service = %service.slug, slot = replica.slot,
                            "handed a renewed certificate to a running server");
                        refreshed += 1;
                    }
                    // Not running is not a failure: the file is in
                    // place, and the next start reads it.
                    Err(error) if service.kind != Kind::Mysql => {
                        tracing::debug!(container = %id, %error, "could not signal")
                    }
                    // MySQL keeps serving the old certificate, and this pass
                    // asks again in a quarter of an hour.
                    Err(error) => {
                        tracing::warn!(container = %id, %error, "a running MySQL refused its renewed certificate")
                    }
                }
            }
        }
        Ok(refreshed)
    }

    async fn reload_certificate(
        &self,
        client: &Containerd,
        service: &Service,
        replica: &Replica,
        id: &str,
    ) -> Result<(), String> {
        // Valkey reads the files again on its own, every
        // `TLS_RELOAD_SECONDS`, and ignores a hang-up.
        if service.kind == Kind::Valkey {
            return Ok(());
        }
        if service.kind != Kind::Mysql {
            return containers::signal(client, id, 1)
                .await
                .map_err(|error| error.to_string());
        }
        let row = databases::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("no engine row")?;
        let address = replica.address.as_deref().ok_or("no address yet")?;
        let request = ContainerRequest {
            command: mysql::reload_tls(address, mysql::PORT, &row.replication_user),
            env: vec![("MYSQL_PWD".to_string(), row.replication_password.clone())],
            ..Default::default()
        };
        self.run_client(
            client,
            service,
            "mysql",
            &format!("{id}.tls"),
            &request,
            ASK_DEADLINE,
        )
        .await
        .map(|_| ())
    }

    /// One command in a container of the engine's own image, on the
    /// host's network, which reaches every bridge on this machine. What it
    /// printed comes back either way.
    async fn run_client(
        &self,
        client: &Containerd,
        service: &Service,
        tool: &str,
        id: &str,
        request: &ContainerRequest,
        deadline: std::time::Duration,
    ) -> Result<String, String> {
        let data_dir = &self.config.node.data_dir;
        let log = logs::prepare(data_dir, id).map_err(|error| error.to_string())?;
        let log = logs::uri(&log);
        let outcome = containers::run_to_completion(
            client,
            id,
            &service.image,
            request,
            None,
            Some(&log),
            deadline,
        )
        .await;
        let said = logs::tail(data_dir, id, 2_000).unwrap_or_default();
        logs::discard(data_dir, id);

        match outcome {
            Ok(0) => Ok(said),
            Ok(code) => Err(format!("{tool} exited {code}: {said}")),
            Err(error) => Err(error.to_string()),
        }
    }

    /// What a pull of `image` presents, and the authority it trusts.
    async fn pulling(&self, image: &str) -> Option<crate::infra::runtime::images::Credential> {
        crate::infra::repositories::registry_credentials::for_reference(&self.database, image)
            .await
            .map(|credential| {
                credential.trusting(crate::infra::runtime::images::hosts_dir(
                    &self.config.node.data_dir,
                ))
            })
    }

    async fn certificate_names(&self, project: &Project, service: &Service) -> Vec<String> {
        certificate_names(&self.database, project, service).await
    }

    /// Refuse an image that says it runs another version than the row.
    ///
    /// Before the certificate, because that step already starts a
    /// container from the image, and an `initdb` from the wrong major
    /// writes a data directory no later fix can take back.
    async fn check_engine_image(
        &self,
        client: &Containerd,
        service: &Service,
        version: &str,
        credential: Option<&crate::infra::runtime::images::Credential>,
    ) -> DeployResult<()> {
        crate::infra::runtime::images::ensure(client, &service.image, credential).await?;
        let config = crate::infra::runtime::images::config(client, &service.image).await?;
        let engine = service.kind.engine().unwrap_or(Engine::Postgres);
        if let Some(other) = engine.other_engine_in(&config.env) {
            return Err(DeployError::Refused(format!(
                "{} is {other}, and this database was made as {} — the node runs {}'s own \
                 tools against it, which that image does not have, so nothing was started. \
                 Make it again with an image built on {}'s",
                service.image,
                engine.label(),
                engine.label(),
                engine.label(),
            )));
        }
        match engine.other_version_in(&config.env, version) {
            None => Ok(()),
            Some(runs) => Err(DeployError::Refused(format!(
                "{} runs {} {runs}, and this database was made as {} {version} — a data \
                 directory belongs to one major version, so nothing was started. Make the \
                 database again with the version the image runs, or an image of {version}",
                service.image,
                engine.label(),
                engine.label(),
            ))),
        }
    }

    /// Put this copy's certificate in its volume, and make sure the
    /// server can read it.
    ///
    /// The certificate comes from the store when the name has one —
    /// which is where ACME puts it, and where `edge::policy` decides
    /// what "renew" means for that name — and is signed by the node's
    /// own CA otherwise. So a database has TLS from its first second,
    /// under whichever source somebody chose, and giving it a public
    /// name later replaces the certificate without changing anything
    /// here.
    ///
    /// Ownership is settled by **asking the image**. Postgres reads the
    /// key as its own unprivileged user, that user is 70 on the alpine
    /// variant and 999 on the debian one, and a node that hard-coded
    /// either would be right until somebody changed the tag. A one-shot
    /// container runs `chown` instead, and only when the file still
    /// belongs to root.
    async fn place_certificate(
        &self,
        client: &Containerd,
        service: &Service,
        names: &[String],
        container_id: &str,
    ) -> DeployResult<()> {
        let data_dir = &self.config.node.data_dir;
        let stored = database_certificate(&self.database, names)
            .await
            .map_err(|error| DeployError::Refused(error.to_string()))?;
        database::write_tls(data_dir, container_id, &stored.cert_pem, &stored.key_pem)?;
        let engine = service.kind.engine().unwrap_or(Engine::Postgres);
        if engine == Engine::Mysql {
            database::record_handed_over(data_dir, container_id, &stored.cert_pem);
        }

        // The archive directory has the same fault as the key: made by
        // the node as root, written by a server that is not. Fixed in
        // the same pass so a database needs one container for both
        // rather than one each.
        let archiving = engine == Engine::Postgres
            && crate::infra::node::settings::archiving(&self.database).await;
        let fix_archive = archiving && database::archive_owner_is_wrong(data_dir, &service.id);

        // Measured for MySQL: a key it cannot read does not stop it. It
        // starts without TLS and then refuses every client, because it
        // requires secure transport.
        if database::tls_owner_is_wrong(data_dir, container_id) || fix_archive {
            let fixer = format!("{container_id}.chown");
            let mut mounts = vec![BindMount {
                source: volumes::ensure(data_dir, container_id, postgres::VOLUME)?,
                destination: engine.data_mount().to_string(),
                read_only: false,
            }];
            let mut what = format!(
                "chown -R {user}:{user} {dir} && chmod 0600 {dir}/server.key",
                user = engine.server_user(),
                dir = engine.tls_dir(),
            );
            if fix_archive {
                mounts.push(BindMount {
                    source: database::archive_dir(data_dir, &service.id),
                    destination: postgres::ARCHIVE_MOUNT.to_string(),
                    read_only: false,
                });
                what.push_str(&format!(
                    " && chown postgres:postgres {}",
                    postgres::ARCHIVE_MOUNT
                ));
            }

            let request = ContainerRequest {
                // `postgres` by name, resolved inside the image by the
                // image. That is the whole point of doing this here.
                command: vec!["sh".into(), "-c".into(), what],
                mounts,
                ..Default::default()
            };
            let credential = self.pulling(&service.image).await;
            let log = logs::prepare(data_dir, &fixer).ok();
            let log = log.map(|path| logs::uri(&path));
            let code = containers::run_to_completion(
                client,
                &fixer,
                &service.image,
                &request,
                credential.as_ref(),
                log.as_deref(),
                std::time::Duration::from_secs(120),
            )
            .await?;
            if code != 0 {
                let said = logs::tail(data_dir, &fixer, 500).unwrap_or_default();
                return Err(DeployError::Refused(format!(
                    "could not give the key to the server's own user (exit {code}): {said}"
                )));
            }
            logs::discard(data_dir, &fixer);
        }
        Ok(())
    }

    /// Copy one running database into a directory, with its own tool.
    ///
    /// **A file copy of a running data directory is not a backup.** It
    /// is a copy taken mid-write, which restores into a server that will
    /// not start — the same class of mistake as copying SQLite by hand.
    /// So the engine takes it: `pg_basebackup`, the same tool and the
    /// same container pattern that seeds a standby, producing something
    /// Postgres opens.
    ///
    /// **From a read-only copy when there is one.** That is the concrete
    /// benefit of having standbys: a base backup is a full read of the
    /// database, and taking it from the primary spends that on the
    /// machine answering the writes. Falls back to the primary when
    /// there is no other copy here, because a backup from the wrong
    /// place beats no backup.
    ///
    /// Returns what it copied, or why it could not. `Ok` means the tool
    /// exited zero and the directory holds what it wrote — nothing here
    /// verifies the archive itself, and a restore is what does.
    /// [`BackedUp::Elsewhere`] when no copy of it is this node's to take.
    ///
    /// Not an error: a database running on another node is **that
    /// node's to back up**, and a caller that read "could not copy it"
    /// would report every service placed elsewhere as a backup that
    /// failed. The distinction is what lets `backup` say "this holds no
    /// database" only when it is true.
    ///
    /// **One that is here and not running is copied as its files lie.**
    /// It used to be answered as one that runs elsewhere: a database
    /// somebody had stopped was left out of every backup taken until it
    /// was started again, each of them reading as good, and retention
    /// dropped the last one that held it. See [`taking`].
    pub async fn back_up_engine(
        &self,
        project: &Project,
        service: &Service,
        into: &std::path::Path,
    ) -> Result<BackedUp, String> {
        let row = databases::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "no engine row".to_string())?;
        let placements = replicas::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?;

        let from = match taking(&placements, row.primary_slot) {
            Taking::Elsewhere => return Ok(BackedUp::Elsewhere),
            Taking::AtRest(primary) => {
                let container = primary.container_id(&project.slug, &service.slug);
                return self.copy_at_rest(row.engine, &container, into).await;
            }
            Taking::Asking(from) => from,
        };
        let address = from.address.clone().unwrap_or_default();

        std::fs::create_dir_all(into).map_err(|error| error.to_string())?;
        let client = Containerd::connect().await.map_err(|e| e.to_string())?;
        let id = format!("{}.backup", from.container_id(&project.slug, &service.slug));

        match row.engine {
            Engine::Postgres => {}
            Engine::Mysql => {
                let request = ContainerRequest {
                    command: mysql::dump_into(
                        &address,
                        mysql::PORT,
                        &row.replication_user,
                        &row.database_name,
                    ),
                    env: vec![("MYSQL_PWD".to_string(), row.replication_password.clone())],
                    mounts: vec![BindMount {
                        source: into.to_path_buf(),
                        destination: mysql::BACKUP_MOUNT.to_string(),
                        read_only: false,
                    }],
                    ..Default::default()
                };
                return self
                    .run_client(
                        &client,
                        service,
                        "mysqldump",
                        &id,
                        &request,
                        BACKUP_DEADLINE,
                    )
                    .await
                    .map(|_| BackedUp::ByItsTool(crate::infra::node::disk::used(into).bytes));
            }
            Engine::Valkey => {
                if !row.mode.keeps_data() {
                    return Err("a cache keeps nothing to back up".into());
                }
                let request = ContainerRequest {
                    command: valkey::dump_into(&address, valkey::PORT, &row.replication_user),
                    env: vec![(
                        valkey::PASSWORD_VARIABLE.to_string(),
                        row.replication_password.clone(),
                    )],
                    mounts: vec![BindMount {
                        source: into.to_path_buf(),
                        destination: valkey::BACKUP_MOUNT.to_string(),
                        read_only: false,
                    }],
                    ..Default::default()
                };
                return self
                    .run_client(
                        &client,
                        service,
                        "valkey-cli",
                        &id,
                        &request,
                        BACKUP_DEADLINE,
                    )
                    .await
                    .map(|_| BackedUp::ByItsTool(crate::infra::node::disk::used(into).bytes));
            }
            Engine::Unknown => return Err("an engine this node does not know".into()),
        }

        let request = ContainerRequest {
            // **The replication role, not the admin one.** A base backup
            // is a replication connection, and `pg_hba.conf` admits
            // those for exactly one user — so the admin's credentials
            // are refused by the line that exists to refuse everybody
            // else. Found on the node, first run: `no pg_hba.conf entry
            // for replication connection from host "10.42.2.1", user
            // "orders"`. The seeder had it right and this copied the
            // shape without the reason.
            command: postgres::base_backup_into(&address, postgres::PORT, &row.replication_user),
            env: vec![("PGPASSWORD".to_string(), row.replication_password.clone())],
            mounts: vec![BindMount {
                source: into.to_path_buf(),
                destination: postgres::BACKUP_MOUNT.to_string(),
                read_only: false,
            }],
            // The host's network, like the seeder: the copy it reads
            // from is on this machine's bridge, and a container in its
            // own namespace would need an address of its own to reach
            // it.
            ..Default::default()
        };

        let data_dir = &self.config.node.data_dir;
        let log = logs::prepare(data_dir, &id).map_err(|error| error.to_string())?;
        let log = logs::uri(&log);
        let outcome = containers::run_to_completion(
            &client,
            &id,
            &service.image,
            &request,
            None,
            Some(&log),
            BACKUP_DEADLINE,
        )
        .await;
        let said = logs::tail(data_dir, &id, 2_000).unwrap_or_default();
        logs::discard(data_dir, &id);

        match outcome {
            Ok(0) => Ok(BackedUp::ByItsTool(
                crate::infra::node::disk::used(into).bytes,
            )),
            Ok(code) => Err(format!("pg_basebackup exited {code}: {said}")),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Asked of the runtime before the copy and again after it, because a
    /// file copy is only what the engine left while nothing writes: one
    /// started in between is a copy taken mid-write, and that is removed
    /// and said, where a backup's other half-written copies are left to be
    /// looked at — `restore-node` puts back every directory it finds.
    async fn copy_at_rest(
        &self,
        engine: Engine,
        container: &str,
        into: &std::path::Path,
    ) -> Result<BackedUp, String> {
        if engine == Engine::Unknown {
            return Err("an engine this node does not know".into());
        }
        let data_dir = &self.config.node.data_dir;
        if !database::holds_data(engine, data_dir, container) {
            return Ok(BackedUp::NothingYet);
        }
        let client = Containerd::connect().await.map_err(|e| e.to_string())?;
        match rest_of(&client, container).await {
            Rest::Resting => {}
            Rest::Running => {
                return Err(
                    "it answers at no address and its container is running, so it is neither \
                     asked nor copied as files"
                        .into(),
                )
            }
            Rest::Unknown(error) => {
                return Err(format!("containerd would not say whether it runs: {error}"))
            }
        }
        let copied = database::copy_at_rest(engine, data_dir, container, into)
            .map_err(|error| error.to_string());
        let outcome = match rest_of(&client, container).await {
            Rest::Resting => copied,
            Rest::Running => Err("it was started while its files were being copied".to_string()),
            Rest::Unknown(error) => Err(format!(
                "containerd would not say whether it was started while its files were being \
                 copied: {error}"
            )),
        };
        match outcome {
            Ok(Some(bytes)) => Ok(BackedUp::AtRest(bytes)),
            Ok(None) => Ok(BackedUp::NothingYet),
            Err(reason) => {
                let _ = std::fs::remove_dir_all(into);
                Err(reason)
            }
        }
    }

    /// Load a dump into a database that holds nothing yet, and say how many
    /// tables it holds afterwards.
    pub async fn import_dump(
        &self,
        project: &Project,
        service: &Service,
        file: &std::path::Path,
    ) -> Result<u64, String> {
        let row = databases::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("that service is not a managed database")?;
        if row.engine == Engine::Unknown {
            return Err(
                "it was made by a newer node, with an engine this one does not know".into(),
            );
        }
        if row.engine == Engine::Valkey {
            return Err("a Valkey dump is placed for its next deployment, not loaded".into());
        }
        let primary = replicas::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|replica| {
                replica.slot == row.primary_slot && replica.is_here() && !replica.evicted()
            })
            .ok_or("its primary does not run on this node, which is where a dump is loaded")?;
        let address = primary
            .address
            .clone()
            .ok_or("its primary has no address yet: deploy it, and load the dump once it runs")?;
        let file =
            std::fs::canonicalize(file).map_err(|error| format!("{}: {error}", file.display()))?;
        if !file.is_file() {
            return Err(format!("{} is not a file", file.display()));
        }
        let compressed = file.extension().is_some_and(|extension| extension == "gz");
        let inside = match compressed {
            true => "dump.sql.gz",
            false => "dump.sql",
        };

        let (tool, count, load, password, mount) = match row.engine {
            Engine::Mysql => (
                "mysql",
                mysql::count_tables(&address, mysql::PORT, &row.admin_user, &row.database_name),
                mysql::load_from(
                    &address,
                    mysql::PORT,
                    &row.admin_user,
                    &row.database_name,
                    inside,
                    compressed,
                ),
                "MYSQL_PWD",
                mysql::IMPORT_MOUNT,
            ),
            _ => (
                "psql",
                postgres::count_tables(
                    &address,
                    postgres::PORT,
                    &row.admin_user,
                    &row.database_name,
                ),
                postgres::load_from(
                    &address,
                    postgres::PORT,
                    &row.admin_user,
                    &row.database_name,
                    inside,
                    compressed,
                ),
                "PGPASSWORD",
                postgres::IMPORT_MOUNT,
            ),
        };
        let env = vec![(password.to_string(), row.admin_password.clone())];
        let client = Containerd::connect().await.map_err(|e| e.to_string())?;
        let id = format!(
            "{}.import",
            primary.container_id(&project.slug, &service.slug)
        );
        let tables = |said: String| {
            said.lines()
                .rev()
                .find_map(|line| line.trim().parse::<u64>().ok())
                .ok_or_else(|| format!("{tool} did not say how many tables there are: {said}"))
        };

        let asked = ContainerRequest {
            command: count.clone(),
            env: env.clone(),
            ..Default::default()
        };
        let before = tables(
            self.run_client(
                &client,
                service,
                tool,
                &format!("{id}.count"),
                &asked,
                ASK_DEADLINE,
            )
            .await?,
        )?;
        if before > 0 {
            return Err(format!(
                "{} already holds {before} table(s). A dump is loaded only into an empty \
                 database: one loaded over another is two databases mixed into something \
                 that looks right",
                service.slug
            ));
        }

        let loading = ContainerRequest {
            command: load,
            env: env.clone(),
            mounts: vec![BindMount {
                source: file.clone(),
                destination: format!("{mount}/{inside}"),
                read_only: true,
            }],
            ..Default::default()
        };
        if let Err(reason) = self
            .run_client(&client, service, tool, &id, &loading, BACKUP_DEADLINE)
            .await
        {
            return Err(match row.engine {
                Engine::Mysql => format!(
                    "{reason}\nMySQL commits each table as it makes it, so the database now \
                     holds part of the dump: delete it and make it again before another try."
                ),
                _ => format!("{reason}\nNothing was kept: the load was one transaction."),
            });
        }

        let asked = ContainerRequest {
            command: count,
            env,
            ..Default::default()
        };
        tables(
            self.run_client(
                &client,
                service,
                tool,
                &format!("{id}.count"),
                &asked,
                ASK_DEADLINE,
            )
            .await?,
        )
    }

    /// Leave an RDB for a Valkey store that holds nothing, for its next
    /// deployment to start from.
    ///
    /// Placed rather than loaded: an RDB is read by the server when it
    /// starts, and only the deploy path knows the server is stopped. Asked
    /// first of the running server, because only it knows whether it is
    /// empty — and refused for a format this Valkey cannot read, which would
    /// otherwise be a server that will not start.
    pub async fn place_valkey_dump(
        &self,
        project: &Project,
        service: &Service,
        file: &std::path::Path,
    ) -> Result<String, String> {
        let row = databases::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("that service is not a managed database")?;
        if !row.mode.keeps_data() {
            return Err(format!(
                "{} is a cache: it keeps nothing, so there is nothing to load into",
                service.slug
            ));
        }
        let primary = replicas::of_service(&self.database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|replica| {
                replica.slot == row.primary_slot && replica.is_here() && !replica.evicted()
            })
            .ok_or("it does not run on this node, which is where a dump is placed")?;
        let address = primary
            .address
            .clone()
            .ok_or("it has no address yet: deploy it, and place the dump once it runs")?;
        let file =
            std::fs::canonicalize(file).map_err(|error| format!("{}: {error}", file.display()))?;
        let mut header = [0u8; 9];
        std::io::Read::read_exact(
            &mut std::fs::File::open(&file)
                .map_err(|error| format!("{}: {error}", file.display()))?,
            &mut header,
        )
        .map_err(|_| format!("{} is too short to be an RDB file", file.display()))?;
        match valkey::rdb_format(&header) {
            None => return Err(format!("{} is not an RDB file", file.display())),
            Some(format) if format > valkey::NEWEST_FORMAT => {
                return Err(format!(
                    "{} is RDB format {format}, which Redis 7.4 and later write; Valkey {} \
                     reads up to format {}. A dump from Valkey, or from Redis 7.2 or earlier, \
                     loads",
                    file.display(),
                    row.version,
                    valkey::NEWEST_FORMAT
                ))
            }
            Some(_) => {}
        }

        let client = Containerd::connect().await.map_err(|e| e.to_string())?;
        let id = primary.container_id(&project.slug, &service.slug);
        let asked = ContainerRequest {
            command: valkey::keyspace(&address, valkey::PORT, &row.replication_user),
            env: vec![(
                valkey::PASSWORD_VARIABLE.to_string(),
                row.replication_password.clone(),
            )],
            ..Default::default()
        };
        let said = self
            .run_client(
                &client,
                service,
                "valkey-cli",
                &format!("{id}.count"),
                &asked,
                ASK_DEADLINE,
            )
            .await?;
        let keys = valkey::keys_in(&said)
            .ok_or_else(|| format!("valkey-cli did not say how many keys there are: {said}"))?;
        if keys > 0 {
            return Err(format!(
                "{} already holds {keys} key(s). A dump is loaded only into an empty one: one \
                 loaded over another is two datasets mixed into something that looks right",
                service.slug
            ));
        }

        database::place_valkey_import(&self.config.node.data_dir, &id, &file)
            .map_err(|error| error.to_string())?;
        Ok(format!(
            "placed: deploy {}/{} again and it starts from the dump. Anything written to it \
             before then is replaced by it",
            project.slug, service.slug
        ))
    }

    /// Ask every primary here what its standbys are doing, and write it
    /// down.
    ///
    /// **Phase 5**, and the failure it makes visible: a standby can be
    /// up, healthy by every measure this node had, and no longer
    /// replicating. The container runs, the process answers, memory and
    /// CPU and disk read normally — and the data is frozen at whatever
    /// moment it stopped. Somebody reading from it gets answers, and
    /// they are old, and nothing said so.
    ///
    /// Asked of the *primary*, because that is the only thing that
    /// knows: `pg_replication_slots` has a row per standby whether or
    /// not it is connected, where `pg_stat_replication` simply omits one
    /// that stopped — absence, which cannot be told from a standby
    /// nobody ever made.
    ///
    /// **Only the primaries on this node.** A database whose primary
    /// lives elsewhere is that node's to ask, and the answer would have
    /// to travel — which is the shape reporting already has and is where
    /// this goes when promotion exists. Today every primary is on the
    /// node that owns the database, because nothing moves one.
    ///
    /// One container per database per pass, ~134 ms measured on the
    /// node. Nothing is recorded when the ask fails: a primary that
    /// could not be reached says nothing about whether a standby is
    /// following, and writing "not following" from a failed question
    /// would be this making the outage up.
    pub async fn ask_replication(&self) -> usize {
        let Ok(services) = services::all(&self.database, None).await else {
            return 0;
        };
        let mut asked = 0;

        for service in services.iter().filter(|service| service.kind.is_database()) {
            let Ok(Some(row)) = databases::of_service(&self.database, &service.id).await else {
                continue;
            };
            if row.engine != Engine::Postgres {
                continue;
            }
            let Ok(Some(project)) =
                crate::infra::repositories::projects::find(&self.database, &service.project_id)
                    .await
            else {
                continue;
            };
            let Ok(placements) = replicas::of_service(&self.database, &service.id).await else {
                continue;
            };
            // The primary, and only if it is here and running.
            let Some(primary) = placements
                .iter()
                .find(|replica| replica.slot == row.primary_slot && replica.is_here())
                .filter(|replica| !replica.evicted())
            else {
                continue;
            };
            let Some(address) = &primary.address else {
                continue;
            };

            match self
                .ask_one(&project, service, &row, address, primary.slot)
                .await
            {
                Ok(states) => {
                    for state in states {
                        let Some(replica) =
                            placements.iter().find(|replica| replica.slot == state.slot)
                        else {
                            continue;
                        };
                        if let Err(error) = replicas::set_following(
                            &self.database,
                            &replica.id,
                            state.active,
                            state.held_bytes.max(0) as u64,
                        )
                        .await
                        {
                            tracing::warn!(%error, slot = state.slot, "could not record it");
                        }
                        self.note_following(
                            project.slug.as_str(),
                            service,
                            state.slot,
                            state.active,
                        )
                        .await;
                        if !state.active {
                            tracing::warn!(
                                service = %service.slug, slot = state.slot,
                                held = state.held_bytes,
                                "a read-only copy is not following its primary"
                            );
                        }
                    }
                    asked += 1;
                }
                // Debug, not warn: a primary that is starting, or a node
                // between deployments, cannot answer — and this runs on
                // a timer, so a warning would be one a minute for as
                // long as it lasted.
                Err(reason) => {
                    tracing::debug!(service = %service.slug, %reason, "could not ask the primary")
                }
            }
        }
        asked
    }

    /// A standby that stops following opens an event and one that follows
    /// again closes it, so the page has when and for how long, not only
    /// what the column says now.
    async fn note_following(&self, project: &str, service: &Service, slot: u32, following: bool) {
        use crate::domain::entities::service_event::EventKind;
        use crate::infra::repositories::service_events::{self, Happened};
        let container =
            crate::domain::entities::replica::container_id_for(project, &service.slug, slot);
        let open = service_events::open(
            &self.database,
            &service.id,
            &container,
            EventKind::Unfollowed,
        )
        .await;
        let outcome = match (open, following) {
            (Ok(Some(event)), true) => {
                service_events::close(&self.database, &event.id, crate::infra::clock::now_ms())
                    .await
            }
            (Ok(None), false) => service_events::record(
                &self.database,
                Happened {
                    container: Some(&container),
                    ..Happened::now(&service.id, EventKind::Unfollowed)
                },
            )
            .await
            .map(|_| ()),
            (Ok(_), _) => Ok(()),
            (Err(error), _) => Err(error),
        };
        if let Err(error) = outcome {
            tracing::warn!(%error, slot, "could not record whether a standby follows");
        }
    }

    /// A database's users, written into its primary after a deployment
    /// that started it or left it running. Not waited for: a server that
    /// is starting refuses for as long as its recovery takes, and the
    /// deployment that started it is done. A failure is said on the copy.
    fn write_users_once_up(
        &self,
        project: &Project,
        service: &Service,
        said: &errand::Database,
        mine: &[Replica],
        up: &[String],
    ) {
        let Some(primary) = mine
            .iter()
            .find(|replica| replica.slot == said.primary_slot && up.contains(&replica.id))
        else {
            return;
        };
        if !matches!(users::statements(said), Ok(Some(_))) {
            return;
        }
        let (database, data_dir) = (self.database.clone(), self.config.node.data_dir.clone());
        let (said, image, replica) = (said.clone(), service.image.clone(), primary.id.clone());
        let container = primary.container_id(&project.slug, &service.slug);
        tokio::spawn(async move {
            let Some(address) = replicas::find(&database, &replica)
                .await
                .ok()
                .flatten()
                .and_then(|replica| replica.address)
            else {
                return;
            };
            if let Err(reason) = users::write(
                &data_dir,
                &container,
                &image,
                &address,
                &said,
                USERS_PATIENCE,
            )
            .await
            {
                tracing::warn!(%container, %reason, "a database's users could not be written");
                let _ = replicas::set_last_error(
                    &database,
                    &replica,
                    Some(&format!("its users could not be written: {reason}")),
                )
                .await;
            }
        });
    }

    /// Make a database's server agree with its users' rows now, for
    /// somebody waiting to hear that a user exists.
    pub async fn apply_users(&self, service: &Service) -> Result<UsersWritten, String> {
        let project =
            crate::infra::repositories::projects::find(&self.database, &service.project_id)
                .await
                .map_err(|error| error.to_string())?
                .ok_or("no project for this database")?;
        self.dispatch_standbys(service).await;
        let Some(instruction::Said::Database(said)) = self
            .instruction_here(&project, service)
            .await
            .map_err(|error| error.to_string())?
        else {
            return Err("this is not a database".into());
        };
        if said.users.is_none() {
            return Ok(UsersWritten::Told);
        }
        users::statements(&said)?;
        let primary = self
            .mine(service)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|replica| replica.slot == said.primary_slot);
        let Some(primary) = primary else {
            return Ok(UsersWritten::Told);
        };
        let running = matches!(
            self.observe(&project, service, &primary).await,
            Observed::Running { .. }
        );
        let Some(address) = primary.address.clone().filter(|_| running) else {
            return Ok(UsersWritten::AtItsNextStart);
        };
        users::write(
            &self.config.node.data_dir,
            &primary.container_id(&project.slug, &service.slug),
            &service.image,
            &address,
            &said,
            3,
        )
        .await?;
        Ok(UsersWritten::Now)
    }

    /// What a service's containers are started with: its groups' variables
    /// under its own, as ever, and what its connections set — over a
    /// group's, because a connection was made for this service, and under
    /// its own, because what somebody typed on the service itself is the
    /// last word there has always been.
    async fn environment_of(
        &self,
        service: &Service,
    ) -> DeployResult<std::collections::BTreeMap<String, String>> {
        let mut env =
            crate::infra::repositories::env_groups::environment(&self.database, service).await?;
        for (name, value) in connections::environment(&self.database, service).await? {
            if !service.env.contains_key(&name) {
                env.insert(name, value);
            }
        }
        Ok(env)
    }

    /// One question, in a container of the engine's own image.
    async fn ask_one(
        &self,
        project: &Project,
        service: &Service,
        row: &crate::domain::entities::database::Database,
        address: &str,
        slot: u32,
    ) -> Result<Vec<postgres::SlotState>, String> {
        let client = Containerd::connect().await.map_err(|e| e.to_string())?;
        let data_dir = &self.config.node.data_dir;
        let asker = format!(
            "{}.ask",
            crate::domain::entities::replica::container_id_for(&project.slug, &service.slug, slot)
        );

        let request = ContainerRequest {
            command: postgres::ask_slots(address, postgres::PORT, &row.admin_user),
            env: vec![("PGPASSWORD".to_string(), row.admin_password.clone())],
            // The host's network — the primary is on this machine's
            // bridge, which the node can reach and a container in its
            // own namespace could not without an address of its own.
            ..Default::default()
        };

        let log = logs::prepare(data_dir, &asker).map_err(|e| e.to_string())?;
        let log = logs::uri(&log);
        let outcome = containers::run_to_completion(
            &client,
            &asker,
            &service.image,
            &request,
            None,
            Some(&log),
            ASK_DEADLINE,
        )
        .await;

        let said = logs::tail(data_dir, &asker, 4_000).unwrap_or_default();
        logs::discard(data_dir, &asker);

        match outcome {
            Ok(0) => Ok(postgres::parse_replication(&said)),
            Ok(code) => Err(format!("psql exited {code}: {said}")),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Unpack a base backup into a copy that is being restored.
    ///
    /// One container of the engine's own image, which is where `tar`,
    /// `gunzip` and the `postgres` user are — the same reasoning as the
    /// seeder, the health check and the ownership fixer.
    ///
    /// **A failure here must stop the deployment.** The alternative is a
    /// server started on an empty or half-unpacked data directory: the
    /// first runs `initdb` and produces a database that looks restored
    /// and holds nothing, and the second is a cluster with some of its
    /// files. Both start. Both are wrong in a way somebody discovers by
    /// reading rows that are not there.
    async fn unpack_base(
        &self,
        client: &Containerd,
        service: &Service,
        id: &str,
        restoring: &database::Restoring,
    ) -> DeployResult<()> {
        let data_dir = &self.config.node.data_dir;
        let unpacker = format!("{id}.unpack");

        let request = ContainerRequest {
            command: postgres::unpack_base(),
            mounts: vec![
                BindMount {
                    source: volumes::ensure(data_dir, id, postgres::VOLUME)?,
                    destination: postgres::DATA_MOUNT.to_string(),
                    read_only: false,
                },
                // Read-only, because this is somebody else's backup and
                // the copy being made from it must not be able to touch
                // it.
                BindMount {
                    source: restoring.base.clone(),
                    destination: postgres::BASE_MOUNT.to_string(),
                    read_only: true,
                },
            ],
            ..Default::default()
        };

        let log = logs::prepare(data_dir, &unpacker).ok();
        let log = log.map(|path| logs::uri(&path));
        let outcome = containers::run_to_completion(
            client,
            &unpacker,
            &service.image,
            &request,
            None,
            log.as_deref(),
            BACKUP_DEADLINE,
        )
        .await;
        let said = logs::tail(data_dir, &unpacker, 1_000).unwrap_or_default();
        logs::discard(data_dir, &unpacker);

        match outcome {
            Ok(0) => {
                tracing::info!(
                    service = %service.slug, from = %restoring.base.display(),
                    target = restoring.target.as_deref().unwrap_or("the end of the log"),
                    "unpacked a base backup; the server will replay from here"
                );
                Ok(())
            }
            Ok(code) => Err(DeployError::Refused(format!(
                "could not unpack the backup (exit {code}): {said}"
            ))),
            Err(error) => Err(DeployError::Refused(error.to_string())),
        }
    }

    /// Copy the primary's data directory into a standby's empty volume.
    ///
    /// A container of its own, run to completion before the standby is
    /// started: the same image, `pg_basebackup` instead of the server,
    /// the volume mounted where the server will find it.
    ///
    /// ## On the host's network, not the project's
    ///
    /// It reaches the primary at the address it will use for ever after
    /// — a bridge address when the primary is here, an overlay one when
    /// it is elsewhere — and the node can reach both without a namespace
    /// of its own. Attaching it to the project's bridge would mean a CNI
    /// address allocated and released for a container that lives for a
    /// minute.
    ///
    /// ## Retried, and then given up on with a reason
    ///
    /// The primary is running before a standby is asked for, but running
    /// is not accepting connections: `initdb` takes seconds and the
    /// first attempt usually lands inside them. So it tries again for a
    /// bounded while and then stops — a failure is an answer, and this
    /// node's rule is that retrying past that is something somebody
    /// asks for.
    async fn seed_standby(
        &self,
        client: &Containerd,
        service: &Service,
        row: &crate::domain::entities::database::Database,
        container_id: &str,
        endpoint: (String, u16),
        slot: u32,
    ) -> DeployResult<()> {
        let data_dir = &self.config.node.data_dir;
        if database::seeded(data_dir, container_id) {
            return Ok(());
        }

        let source = volumes::ensure(data_dir, container_id, postgres::VOLUME)?;
        let seeder = format!("{container_id}.seed");
        let request = ContainerRequest {
            command: postgres::base_backup(
                &endpoint.0,
                endpoint.1,
                &row.replication_user,
                &postgres::slot_name(slot),
            ),
            env: vec![
                // In the environment, not the command: a command is in
                // the container's spec on disk and in `ctr containers
                // info`.
                ("PGPASSWORD".to_string(), row.replication_password.clone()),
            ],
            mounts: vec![BindMount {
                source,
                destination: postgres::DATA_MOUNT.to_string(),
                read_only: false,
            }],
            // The host's network — see above — and so no `resolv.conf`
            // of the node's either: it already has the host's.
            ..Default::default()
        };

        let credential = self.pulling(&service.image).await;

        let mut last = String::new();
        for attempt in 1..=SEED_ATTEMPTS {
            let log = logs::prepare(data_dir, &seeder).ok();
            let log = log.map(|path| logs::uri(&path));
            let outcome = containers::run_to_completion(
                client,
                &seeder,
                &service.image,
                &request,
                credential.as_ref(),
                log.as_deref(),
                SEED_DEADLINE,
            )
            .await;

            match outcome {
                Ok(0) => {
                    tracing::info!(service = %service.slug, slot, attempt, "seeded a standby");
                    logs::discard(data_dir, &seeder);
                    return Ok(());
                }
                // What the tool said, which is the whole reason the log
                // exists: an exit code alone sends somebody to read a
                // container that has already been removed.
                Ok(code) => {
                    last = logs::tail(data_dir, &seeder, 1_000)
                        .unwrap_or_else(|| format!("pg_basebackup exited {code}"));
                }
                Err(error) => last = error.to_string(),
            }

            tracing::warn!(
                service = %service.slug, slot, attempt, reason = %last,
                "could not seed a standby yet"
            );
            if attempt < SEED_ATTEMPTS {
                tokio::time::sleep(SEED_PAUSE).await;
            }
        }

        Err(DeployError::Refused(format!(
            "could not copy the primary into this replica after {SEED_ATTEMPTS} attempts: {last}"
        )))
    }

    /// Throw away everything this service's copies here stored.
    ///
    /// **Irreversible, and the only caller is a deletion somebody
    /// confirmed.** Nothing else on the node removes a volume: a
    /// directory whose rows went away is an orphan `doctor` reports and
    /// somebody can still recover from, and that is the right side to
    /// err on for the one copy of a database.
    ///
    /// Before the rows, always. The directory is named after the
    /// container id, which is derived from the rows — so deleting them
    /// first leaves bytes on the disk that nothing can name.
    ///
    /// **And what its earlier copies stored, which no row names any
    /// more.** A copy taken away by running fewer keeps its volume, as
    /// [`Self::forget_replica`] says it must, so the rows alone left that
    /// directory behind a deletion somebody had confirmed.
    pub async fn discard_storage(&self, project: &Project, service: &Service) {
        let placements = match replicas::of_service(&self.database, &service.id).await {
            Ok(placements) => placements,
            Err(error) => {
                tracing::warn!(service = %service.slug, %error, "could not read what to discard");
                return;
            }
        };

        let mut ids: Vec<String> = placements
            .iter()
            .filter(|replica| replica.is_here())
            .map(|replica| replica.container_id(&project.slug, &service.slug))
            .collect();
        for left in volumes::kept_for(&self.config.node.data_dir, &project.slug, &service.slug) {
            if !ids.contains(&left) {
                ids.push(left);
            }
        }

        for id in ids {
            if let Err(error) = volumes::discard(&self.config.node.data_dir, &id) {
                // Said out loud and carried on from: the rows are going
                // either way, and storage this node could not remove is
                // something `doctor` will list rather than something
                // that should stop a deletion somebody asked for.
                tracing::warn!(container = %id, %error, "could not discard a copy's data");
            }
            database::discard(&self.config.node.data_dir, &id);
            // The names it was given and what it said. Neither is data
            // anybody wants back — both are rebuilt from the rows — but
            // a file per container that ever existed is a directory
            // nobody prunes.
            hosts::discard(&self.config.node.data_dir, &id);
            logs::discard(&self.config.node.data_dir, &id);
        }
        database::discard_archive(&self.config.node.data_dir, &service.id);
    }

    /// What a managed engine needs, or `None` for an ordinary
    /// container.
    ///
    /// Reads the rows and writes the generated files. The arithmetic is
    /// `crate::domain::policies::postgres`, which is pure; this is the part that has
    /// to know where the other copies are.
    async fn prepare_engine(
        &self,
        project: &Project,
        service: &Service,
        replica: &Replica,
        net: &ProjectNetwork,
        said: Option<&instruction::Said>,
    ) -> DeployResult<Option<database::Preparation>> {
        if !service.kind.is_database() {
            return Ok(None);
        }
        let Some(row) = databases::of_service(&self.database, &service.id).await? else {
            // A managed service with no engine row is a service this
            // node cannot start correctly, and starting it as a plain
            // container would be an empty database that looks like it
            // worked.
            return Err(DeployError::Refused(format!(
                "{} is a managed database with no engine row",
                service.slug
            )));
        };

        // The engine as the instruction says it, which on a node holding a
        // copy is what its row was written from, and here is what every
        // such node is told: where a standby follows, who may follow the
        // primary, and whether clients come from outside the project.
        let row = match said {
            Some(instruction::Said::Database(said)) => {
                instruction::engine(&service.id, Some(&row), said)
            }
            _ => row,
        };

        // An address of its own, for any copy that has not got one yet.
        //
        // Here rather than only in `crate::features::databases::create_database_command::create`, because a copy
        // added afterwards — from the placement form, or by an errand —
        // goes through neither. On a node, the second replica of a
        // database came up on whatever `host-local` had next and with no
        // reservation at all, so its address was one nothing would keep.
        if replica.is_here() && replica.reserved_host.is_none() {
            replicas::reserve_host(&self.database, &project.id, &replica.id).await?;
        }
        // Read after reserving, so `wanted` below sees it on the first
        // deployment rather than the second.
        let placements = replicas::of_service(&self.database, &service.id).await?;
        let nodes = crate::infra::network::all(&self.database).await?;
        let container_id = replica.container_id(&project.slug, &service.slug);
        let role = match (row.engine, row.role_of(replica.slot)) {
            (Engine::Unknown, _) => {
                return Err(DeployError::Refused(format!(
                    "{} was made by a newer node, with an engine this one does not know",
                    service.slug
                )))
            }
            (engine, postgres::Role::Standby) if !engine.has_standbys() => {
                return Err(DeployError::Refused(format!(
                    "slot {} of {} would be a read-only copy, and {} has none yet",
                    replica.slot,
                    service.slug,
                    engine.label()
                )))
            }
            // Once the load has happened the backup is nothing to this copy,
            // and a retention pass may already have removed it.
            (Engine::Mysql, postgres::Role::Restoring)
                if database::mysql_restored(&self.config.node.data_dir, &container_id) =>
            {
                postgres::Role::Primary
            }
            (Engine::Valkey, postgres::Role::Restoring)
                if database::valkey_restored(&self.config.node.data_dir, &container_id) =>
            {
                postgres::Role::Primary
            }
            (_, role) => role,
        };

        // Where a standby dials. Refused rather than started without
        // one: a standby with nowhere to follow would come up holding a
        // copy of somebody's data and answering as though it were
        // current.
        let primary = match role {
            // A restored copy dials nobody: it replays an archive
            // rather than following a server.
            postgres::Role::Primary | postgres::Role::Restoring => None,
            postgres::Role::Standby => {
                let endpoint = self.primary_endpoint(&row, &placements, &nodes, net)?;
                if endpoint.is_none() {
                    return Err(DeployError::Refused(format!(
                        "the primary of {} has no address this node can reach yet",
                        service.slug
                    )));
                }
                endpoint
            }
        };

        let replication_from = replication_sources(&row, &placements, &nodes, net);

        let published = row.owner_published
            || ports::of_service(&self.database, &service.id)
                .await?
                .iter()
                .any(|port| port.host_port.is_some());

        // Said out loud, because the two are the same image and the
        // same page and they are not the same container: one accepts
        // writes and the other refuses them. On a node run this line is
        // how you tell which one just started.
        tracing::info!(
            service = %service.slug,
            slot = replica.slot,
            role = role.as_str(),
            standbys = replication_from.len(),
            "preparing a database copy"
        );

        let archiving = crate::infra::node::settings::archiving(&self.database).await;
        // Where a restore reads from. The archive is the **original's** —
        // a restore replays somebody else's log — and this is the one
        // place the two are connected.
        //
        // The container id comes off the end of the backup path, which
        // is a derivation and worth naming as one: `back_up_engines`
        // writes each volume as `volumes/<container id>`. The archive is
        // keyed on the service, so the id is turned into the one service
        // in this project that has it — which is the original by
        // construction, because `restore_one` takes only a backup whose
        // copy names that service. What guards the layout is the
        // manifest's `format`.
        let restoring = match (&row.restored_from, role) {
            (Some(from), postgres::Role::Restoring) => {
                // The **original's** container id, off the end of the
                // string and not off a fetched directory: what it keys is
                // the archive on this node, which is the original's and
                // is where the replay reads from.
                let container = from
                    .trim_end_matches('/')
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                // A backup that is not on this machine is brought here
                // first. This is the case a schedule creates: with a
                // remote destination the local staging copy is removed
                // the moment the transfer succeeds, so the only copy of
                // last Tuesday is in the bucket.
                //
                // Here rather than in `restore_one` because a download is
                // minutes and a form is not: the rows exist immediately,
                // the deployment does the work, and a fetch that fails
                // lands on the replica's row like every other deployment
                // failure. `fetch_dir` is convergent, so a retry does not
                // pay for the bytes twice.
                let base = match crate::infra::backup::destination::Destination::parse(from) {
                    Ok(remote) if remote.is_remote() => {
                        let into = database::fetched_dir(&self.config.node.data_dir, &container_id);
                        tracing::info!(
                            service = %service.slug,
                            from = %remote.display(),
                            "fetching a backup to restore from"
                        );
                        crate::infra::backup::destination::fetch_dir(&remote, &into, &self.config)
                            .await
                            .map_err(|reason| {
                                DeployError::Refused(format!(
                                    "the backup could not be fetched from {}: {reason}",
                                    remote.display()
                                ))
                            })?
                    }
                    _ => std::path::PathBuf::from(from),
                };
                let original = services::all(&self.database, Some(&project.id))
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .find(|candidate| format!("{}.{}", project.slug, candidate.slug) == container)
                    .map(|found| found.id)
                    .unwrap_or(container);
                Some(database::Restoring {
                    archive: database::archive_dir(&self.config.node.data_dir, &original),
                    base,
                    target: row.recovery_target.clone(),
                })
            }
            _ => None,
        };

        Ok(Some(database::prepare(&database::Plan {
            archiving,
            restoring,
            data_dir: &self.config.node.data_dir,
            container_id: &container_id,
            database: &row,
            role,
            memory_limit: service.memory_limit,
            subnet: net.subnet(),
            replication_from,
            published,
            primary,
        })?))
    }

    /// Where this database's primary answers, from here.
    ///
    /// Two cases, and they are different addresses rather than two ways
    /// of writing one:
    ///
    /// * **The primary is on this node.** Its own address on the
    ///   project's bridge, which is reserved and so does not move.
    /// * **The primary is elsewhere.** That node's overlay address and
    ///   the port *it* bound for this copy. Never the container's own:
    ///   a bridge address names a different container on every machine,
    ///   which is the rule phase 7 already records.
    ///
    /// `None` when the second case has not settled yet: the port comes
    /// out of the other node's port space and travels home on a report,
    /// so there is a window where the answer is honestly not known.
    fn primary_endpoint(
        &self,
        row: &crate::domain::entities::database::Database,
        placements: &[Replica],
        nodes: &[crate::infra::network::Node],
        net: &ProjectNetwork,
    ) -> DeployResult<Option<(String, u16)>> {
        // What this node was told, when it was told. A node holding a
        // standby has no row for the primary and never will — the
        // errand carried the address, and reading rows here would find
        // nothing and refuse a deployment that is perfectly possible.
        if let Some(told) = &row.primary_endpoint {
            let (host, port) = told
                .rsplit_once(':')
                .ok_or_else(|| DeployError::Refused(format!("{told:?} is not host:port")))?;
            let port: u16 = port
                .parse()
                .map_err(|_| DeployError::Refused(format!("{told:?} is not host:port")))?;
            return Ok(Some((host.to_string(), port)));
        }

        let Some(primary) = placements
            .iter()
            .find(|replica| replica.slot == row.primary_slot)
        else {
            return Ok(None);
        };

        match &primary.node_id {
            None => match primary.reserved_host {
                Some(host) => Ok(Some((
                    net.reserved_address(host)?.to_string(),
                    postgres::PORT,
                ))),
                None => Ok(None),
            },
            Some(node_id) => {
                let overlay = nodes
                    .iter()
                    .find(|node| &node.id == node_id)
                    .and_then(|node| node.overlay_ip.clone());
                Ok(match (overlay, primary.overlay_port) {
                    (Some(address), Some(port)) => Some((address, port)),
                    _ => None,
                })
            }
        }
    }

    /// The directories this copy's volumes live in, made if they are
    /// not there.
    ///
    /// Keyed on the container id, so two copies on one node get two
    /// directories — the rule `platform::volumes` exists to hold, and
    /// the one that stops two database servers writing one data
    /// directory.
    fn mounts_for(
        &self,
        container_id: &str,
        declared: &[(String, String)],
    ) -> DeployResult<Vec<BindMount>> {
        declared
            .iter()
            .map(|(name, path)| {
                let source = volumes::ensure(&self.config.node.data_dir, container_id, name)?;
                Ok(BindMount {
                    source,
                    destination: path.clone(),
                    read_only: false,
                })
            })
            .collect()
    }

    /// This node's own address on the overlay, if it is on one.
    async fn overlay_address(&self) -> Option<String> {
        crate::infra::network::me(&self.database)
            .await
            .ok()
            .flatten()
            .and_then(|me| me.overlay_ip)
    }

    async fn network_of(&self, project: &Project) -> Option<ProjectNetwork> {
        let index =
            crate::infra::repositories::projects::ensure_network_index(&self.database, &project.id)
                .await
                .ok()?;
        ProjectNetwork::new(index).ok()
    }

    /// Write the resolver list containers get.
    ///
    /// The host's own `/etc/resolv.conf` usually cannot be reused: on
    /// anything running systemd-resolved it names `127.0.0.53`, which
    /// inside a container's own namespace is the container itself.
    /// systemd keeps the real upstreams in a second file, and that is
    /// the one to copy.
    fn write_resolv_conf(&self) -> std::io::Result<()> {
        let sources = [
            // systemd-resolved's upstream list, not its stub.
            "/run/systemd/resolve/resolv.conf",
            "/etc/resolv.conf",
        ];

        let nameservers: Vec<String> = sources
            .iter()
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .find_map(|contents| {
                let servers = usable_nameservers(&contents);
                (!servers.is_empty()).then_some(servers)
            })
            .unwrap_or_else(|| {
                // Nothing usable on the host. A container with no
                // resolver fails in ways that look like the image's
                // fault, so the node picks two well-known ones and
                // says loudly that it did.
                tracing::warn!(
                    "no usable nameserver on this host; containers will use 1.1.1.1 and 8.8.8.8"
                );
                vec!["1.1.1.1".into(), "8.8.8.8".into()]
            });

        let body = format!(
            "# Written by wabot-deploy for containers. The host's own\n\
             # resolv.conf often names a loopback stub, which inside a\n\
             # container's namespace is the container.\n{}\n",
            nameservers
                .iter()
                .map(|server| format!("nameserver {server}"))
                .collect::<Vec<_>>()
                .join("\n")
        );

        if let Some(parent) = self.resolv_conf.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.resolv_conf, body)
    }
}

/// The port handed to the container as `PORT`.
///
/// A service can declare several; the one an application should bind
/// by default is the one that serves the site, and failing that the
/// lowest it declared. Guessing wrong is harmless — `PORT` is a hint
/// most runtimes read and none require — but guessing the *admin*
/// port of a service that also serves a site would be the one wrong
/// answer that looks right.
fn primary_port(ports: &[Port]) -> Option<u16> {
    let with_hostname = ports
        .iter()
        .filter(|port| port.hostname.is_some())
        .map(|port| port.container_port)
        .min();
    with_hostname.or_else(|| ports.iter().map(|port| port.container_port).min())
}

/// What a database presents for these names.
///
/// What the store holds when somebody else keeps it fresh — an authority,
/// a file, or the owner that sent it to the node holding its primary — and
/// a leaf from this node's authority otherwise. Ours is ours to reissue, and
/// `ensure_self_signed` is convergent: it returns the stored one untouched
/// while it is fresh and still covers the names.
///
/// One function for the three places that ask — a deployment, the renewal
/// pass and the instruction to a node holding the primary — because two of
/// them deciding differently installed a certificate whose names had
/// changed.
pub async fn database_certificate(
    database: &SqliteDatabase,
    names: &[String],
) -> Result<crate::infra::edge::certs::StoredCert, crate::infra::edge::certs::CertError> {
    use crate::infra::edge::certs::Source;
    let Some(primary) = names.first() else {
        return Err(crate::infra::edge::certs::CertError::Invalid(
            "a database needs a name to have a certificate for".into(),
        ));
    };
    match crate::infra::edge::certs::load(database, primary).await {
        Ok(Some(found))
            if matches!(found.source, Source::Acme | Source::File | Source::Received) =>
        {
            Ok(found)
        }
        _ => crate::infra::edge::certs::ensure_self_signed(database, primary, names).await,
    }
}

/// The name a database answers to from outside its project: chosen, told
/// or derived, in that order. `None` when there is nothing to derive one
/// from, which leaves it the short names alone.
pub async fn qualified_database_name(
    database: &SqliteDatabase,
    project: &Project,
    service: &Service,
) -> Option<String> {
    // The **owner's** domain when this copy is held for somebody else. A
    // certificate for a name built from this machine's domain would be a
    // name no client writes: the database is not this node's, and
    // neither is what it is called.
    let domain = match databases::of_service(database, &service.id).await {
        Ok(Some(row)) if row.owner_domain.is_some() => row.owner_domain,
        // And an organisation's own domain when the project is one's.
        // The same function `write_hosts` asks, so what a certificate
        // covers is exactly what `/etc/hosts` resolves — the two drifted
        // once already and the failure was a client dialling a name no
        // certificate held.
        _ => {
            let node_domain = crate::infra::node::settings::domain(database).await;
            crate::infra::repositories::project_domain::domain_for(
                database,
                project,
                node_domain.as_deref(),
            )
            .await
        }
    };
    // The name the operator chose, or the one every database had before
    // they could — one function, so the certificate covers exactly what
    // `/etc/hosts` resolves. Two builders of this drifted once already and
    // the failure was a client dialling a name no certificate held.
    crate::infra::deploy::database::qualified_name(
        database,
        service,
        &project.slug,
        domain.as_deref(),
    )
    .await
    .ok()
    .flatten()
}

/// The names a database's certificate has to cover.
///
/// The short ones a container in the project would use, and the
/// qualified one that is also the public name — the only one a public
/// authority can sign, and so the only one that verifies when the policy
/// for it is `Acme`.
///
/// A free function because the certificate loop needs the same answer
/// and has no `Deployer`: a database's names are not names the edge was
/// asked to serve, so anything reasoning about what this node still
/// wants a certificate for has to ask here too.
pub async fn certificate_names(
    database: &SqliteDatabase,
    project: &Project,
    service: &Service,
) -> Vec<String> {
    let qualified = qualified_database_name(database, project, service).await;
    let mut names = Vec::new();

    // Both names, and the read pool's is not optional: a client
    // connecting to `orders-ro` with `verify-full` checks the name it
    // dialled against the certificate, and a certificate that covered
    // only the primary's name would fail every read. The pool is the
    // same database, so it is the same certificate with one more name on
    // it rather than a second certificate.
    for (slug, qualified) in [
        (service.slug.clone(), qualified.clone()),
        (
            format!("{}{}", service.slug, hosts::READ_ONLY),
            qualified.as_deref().map(hosts::pool_name),
        ),
    ] {
        if let Some(qualified) = qualified {
            // First, so the qualified one is the common name: it is the
            // only one a public authority could sign, and the one a
            // client outside this node would use.
            names.push(qualified);
        }
        names.push(slug.clone());
        names.push(format!("{slug}.{}", project.slug));
    }
    names
}

/// Every name this node stores a **database** certificate under.
///
/// The first name of each managed service's set, because that is the key
/// `refresh_certificates` writes it under — see there.
/// The cgroup a pid is in, on a v2 tree.
///
/// One line, `0::/the/path`. A v1 tree has one line per controller and no
/// unified path, which is a node this product refuses at install — see
/// `preflight`.
fn cgroup_of(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/cgroup"))
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("0::").map(str::to_string))
}

/// The names a **public** authority should be asked to sign for one key.
///
/// Every other name is itself. A database is two: the qualified primary
/// and the qualified read pool, which change together and have to be on
/// one certificate — a client dialling `orders-ro` with `verify-full`
/// checks the name it asked for, so an order carrying only the primary is
/// every read failing.
///
/// **And only the qualified ones.** `orders` and `orders.db-test` resolve
/// inside the project and nowhere else, so no authority can validate them:
/// there is no challenge to pass for a name that does not exist outside
/// this node. Choosing a public authority for a database therefore costs
/// the short names their verification — the page says so, and this is
/// where it becomes true.
pub async fn public_names_for(database: &SqliteDatabase, key: &str) -> Vec<String> {
    let projects = crate::infra::repositories::projects::all(database)
        .await
        .unwrap_or_default();
    for service in services::all(database, None).await.unwrap_or_default() {
        if !service.kind.is_database() {
            continue;
        }
        let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
            continue;
        };
        let names = certificate_names(database, project, &service).await;
        if names.first().map(String::as_str) != Some(key) {
            continue;
        }
        // Qualified only, which is what having a dot past the project
        // means here — see `certificate_names`, which puts them first.
        return vec![key.to_string(), hosts::pool_name(key)];
    }
    vec![key.to_string()]
}

pub async fn database_certificate_keys(database: &SqliteDatabase) -> DeployResult<Vec<String>> {
    let projects = crate::infra::repositories::projects::all(database).await?;
    let mut keys = Vec::new();
    for service in services::all(database, None).await? {
        if !service.kind.is_database() {
            continue;
        }
        let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
            continue;
        };
        if let Some(primary) = certificate_names(database, project, &service)
            .await
            .into_iter()
            .next()
        {
            keys.push(primary);
        }
    }
    Ok(keys)
}

/// How long a container gets to exit before it is killed.
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// How many times a standby's seed is tried, and how long it waits
/// between.
///
/// The primary is up before a standby is asked for, but running is not
/// accepting connections — `initdb` takes seconds, and the first attempt
/// lands inside them. Six tries over a minute covers that without
/// holding a job for the five minutes a real outage would take.
/// How long a container gets to fail at starting before the deploy path
/// stops watching. Long enough for Postgres to read its configuration
/// and refuse it, short enough not to hold the job.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(3);

const SEED_ATTEMPTS: u32 = 6;
const SEED_PAUSE: std::time::Duration = std::time::Duration::from_secs(10);

/// How long one `pg_basebackup` gets. Generous, because it is copying a
/// database over a network — and bounded, because a job that never ends
/// is a queue that never moves.
const SEED_DEADLINE: std::time::Duration = std::time::Duration::from_secs(1800);

/// How long one question to a primary may take.
///
/// Short: it is a connect and a single-row query against a server on
/// this machine's own bridge, measured at 134 ms end to end including
/// the container. A generous deadline here would mean a pass that takes
/// longer than the interval between passes when a primary is unwell —
/// which is exactly when the pass matters.
/// How long a base backup may take.
///
/// Half an hour, which is the seeding deadline's reasoning at a
/// different scale: this reads the whole database over a socket, and a
/// deadline shorter than the data is a backup that can never succeed on
/// a large one. It is a bound against a hang, not a promise about speed.
const BACKUP_DEADLINE: std::time::Duration = std::time::Duration::from_secs(1800);

const ASK_DEADLINE: std::time::Duration = std::time::Duration::from_secs(15);

/// How many times a primary that was just started is tried before its
/// users are given up on, two seconds apart: five minutes, which is a
/// recovery from a long log on a small machine.
const USERS_PATIENCE: u32 = 150;

/// What became of a database's users when somebody asked for them to be
/// written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsersWritten {
    /// The server has them.
    Now,
    /// The primary is on another node, which was told.
    Told,
    /// Nothing is running to write them into; its next start does.
    AtItsNextStart,
}

/// The nameservers in a `resolv.conf` that a container could use.
///
/// Two kinds are dropped, both learned from a container that could not
/// resolve anything:
///
/// * **Loopback.** They name the host's own stub resolver, and inside
///   the container's namespace `127.0.0.53` is the container.
/// * **IPv6.** A project bridge is IPv4-only, so an IPv6 resolver is
///   unreachable from inside. Whether that matters depends on the
///   client: `wget` walks the list and falls through to the IPv4 ones,
///   `nslookup` tries the first and reports "Network unreachable". A
///   resolver list where DNS works for some programs and not others is
///   worse than a shorter one.
fn usable_nameservers(contents: &str) -> Vec<String> {
    contents
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let address = line.strip_prefix("nameserver ")?.trim();
            let parsed: std::net::IpAddr = address.parse().ok()?;
            (parsed.is_ipv4() && !parsed.is_loopback()).then(|| address.to_string())
        })
        .collect()
}
/// Everywhere a replication connection to this database may come from.
///
/// **Two kinds, and the second is not a standby at all.**
///
/// * A **standby** on another node arrives as that node's overlay
///   address: a packet forwarded from the port this node binds on its
///   overlay is not rewritten, so what Postgres sees is the far node's
///   address. One on *this* node streams from its own bridge address,
///   which is why a local one needs the whole `/24`.
/// * **This node itself**, from the bridge gateway. Work the node runs
///   dials a container from the host's network namespace and so has no
///   bridge address of its own — that is how a local standby is seeded,
///   and it is also how **`backup` takes a base backup of every managed
///   database, standby or not.**
///
/// That last line is the fix for a bug found on `node-1`: the gateway
/// was admitted only when a standby happened to run here, so a database
/// with no read replica could not be backed up at all. `wabot-deploy
/// backup` was refused with `no pg_hba.conf entry for replication
/// connection from host "10.42.2.1"` and produced a backup holding no
/// database — while reporting success, because nothing compared what it
/// held against what this node has.
///
/// The gateway is a `/32` rather than the subnet on purpose. It is an
/// address no container can be given, so admitting it grants nothing to
/// anything running on the bridge; the subnet is added only for the case
/// that genuinely needs it.
fn replication_sources(
    row: &crate::domain::entities::database::Database,
    placements: &[Replica],
    nodes: &[crate::infra::network::Node],
    net: &ProjectNetwork,
) -> Vec<String> {
    let standbys = || {
        placements
            .iter()
            .filter(|other| row.role_of(other.slot) == postgres::Role::Standby)
            .filter(|other| !other.evicted())
    };
    let mut from: Vec<String> = match &row.replication_from {
        Some(told) => told.clone(),
        None => standbys()
            .filter_map(|other| other.node_id.as_deref())
            .filter_map(|node_id| {
                nodes
                    .iter()
                    .find(|node| node.id == node_id)
                    .and_then(|node| node.overlay_ip.clone())
                    .map(|address| format!("{address}/32"))
            })
            .collect(),
    };
    from.push(format!("{}/32", net.gateway()));
    if standbys().any(|other| other.is_here()) {
        from.push(net.subnet());
    }
    from.sort();
    from.dedup();
    from
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deployment fetches its image before it takes down the copy that is
    /// running, and refuses without touching it when the fetch fails.
    ///
    /// Read off the source, because nothing in a test can reach containerd.
    /// The container was removed first, so `nubo-testing` was down for the
    /// whole of a sixteen-minute pull on node-l1 (2026-11-17).
    #[test]
    fn a_deployment_fetches_its_image_before_it_takes_down_the_running_copy() {
        let source = include_str!("mod.rs");
        let body = source
            .split("async fn try_deploy(")
            .nth(1)
            .expect("the deployment of one copy")
            .split("\n    }\n")
            .next()
            .expect("its body");

        let fetched = body.find("images::ensure(").expect("the fetch");
        let refused = body.find("NotFetched").expect("the fetch's own refusal");
        let removed = body.find("containers::remove(").expect("the teardown");
        assert!(
            fetched < removed,
            "the running copy is removed before the image is fetched"
        );
        assert!(
            refused < removed,
            "a failed fetch reaches the teardown before it refuses"
        );
        assert_eq!(
            body.matches("images::ensure(").count(),
            1,
            "fetched once, before anything"
        );
    }

    fn a_copy(slot: u32, node_id: Option<&str>, address: Option<&str>) -> Replica {
        Replica {
            id: format!("rp-{slot}"),
            service_id: "svc-1".into(),
            node_id: node_id.map(str::to_string),
            slot,
            address: address.map(str::to_string),
            overlay_port: None,
            overlay_ports: Default::default(),
            last_error: None,
            evicted_at: None,
            reserved_host: None,
            memory_bytes: None,
            disk_bytes: None,
            cpu_millicores: None,
            following: None,
            wal_held: None,
            placed_by: None,
            placed_note: None,
        }
    }

    /// A database stopped on the VM node was answered as one that "runs
    /// elsewhere, and is that node's": no copy here had an address, and
    /// that was the only question asked. Every backup taken while it was
    /// stopped left it out and read as good (2026-12-23).
    #[test]
    fn a_database_stopped_here_is_taken_from_its_primarys_files() {
        let stopped = [a_copy(1, None, None), a_copy(2, None, None)];
        assert!(matches!(
            taking(&stopped, 1),
            Taking::AtRest(primary) if primary.slot == 1
        ));

        let its_standby_only = [a_copy(1, Some("nd-other"), None), a_copy(2, None, None)];
        assert!(
            matches!(taking(&its_standby_only, 1), Taking::Elsewhere),
            "a standby's files are what it had replayed, and its primary is another node's"
        );

        let thrown_off = [Replica {
            evicted_at: Some(1),
            ..a_copy(1, None, None)
        }];
        assert!(matches!(taking(&thrown_off, 1), Taking::Elsewhere));
        assert!(matches!(taking(&[], 1), Taking::Elsewhere));
    }

    #[test]
    fn a_copy_that_answers_is_asked_and_a_standby_before_the_primary() {
        let both = [
            a_copy(1, None, Some("10.42.2.251")),
            a_copy(2, None, Some("10.42.2.252")),
        ];
        assert!(matches!(
            taking(&both, 1),
            Taking::Asking(standby) if standby.slot == 2
        ));

        let standby_down = [a_copy(1, None, Some("10.42.2.251")), a_copy(2, None, None)];
        assert!(matches!(
            taking(&standby_down, 1),
            Taking::Asking(primary) if primary.slot == 1
        ));

        let primary_down = [a_copy(1, None, None), a_copy(2, None, Some("10.42.2.252"))];
        assert!(
            matches!(taking(&primary_down, 1), Taking::Asking(standby) if standby.slot == 2),
            "one that answers is asked before any file is read"
        );
    }

    /// A database with no read replica can still be backed up.
    ///
    /// The bug this guards was found on `node-1`: the bridge gateway was
    /// admitted for replication only when a standby happened to run
    /// here, and `backup` takes its base backup from that very address —
    /// from the host's network namespace, for every managed database.
    /// So `wabot-deploy backup` was refused with `no pg_hba.conf entry
    /// for replication connection from host "10.42.2.1"`, and the backup
    /// held no database at all.
    #[test]
    fn the_node_may_take_a_base_backup_of_a_database_with_no_standby() {
        let net = ProjectNetwork::new(2).expect("a project network");
        let row = crate::domain::entities::database::Database {
            service_id: "svc-1".into(),
            engine: crate::domain::entities::database::Engine::Postgres,
            mode: crate::domain::entities::database::Mode::Store,
            version: "17".into(),
            admin_user: "orders".into(),
            admin_password: "x".into(),
            database_name: "orders".into(),
            replication_user: "wabot_replication".into(),
            replication_password: "y".into(),
            primary_slot: 1,
            primary_endpoint: None,
            owner_domain: None,
            restored_from: None,
            recovery_target: None,
            replication_from: None,
            owner_name: None,
            owner_published: false,
        };
        let replica = |slot: u32, node_id: Option<&str>| Replica {
            id: format!("rp-{slot}"),
            service_id: "svc-1".into(),
            node_id: node_id.map(str::to_string),
            slot,
            address: Some(format!("10.42.2.{}", 250 + slot)),
            overlay_port: None,
            overlay_ports: Default::default(),
            last_error: None,
            evicted_at: None,
            reserved_host: Some(u8::try_from(250 + slot).expect("a host octet")),
            memory_bytes: None,
            disk_bytes: None,
            cpu_millicores: None,
            following: None,
            wal_held: None,
            placed_by: None,
            placed_note: None,
        };

        // One copy, here, and nothing following it.
        let alone = replication_sources(&row, &[replica(1, None)], &[], &net);
        assert_eq!(
            alone,
            vec!["10.42.2.1/32".to_string()],
            "the gateway is what the node's own base backup arrives from"
        );

        // A standby on another node: its overlay address, and still the
        // gateway.
        let nodes = vec![crate::infra::network::Node {
            update_note: None,
            version: None,
            wanted_version: None,
            id: "nd-other".into(),
            name: "other".into(),
            kind: crate::infra::network::Kind::Private,
            endpoint: None,
            public_key: None,
            overlay_ip: Some("10.42.0.4".into()),
            is_self: false,
            last_seen_at: None,
            allows: Vec::new(),
            usage: None,
            draining_at: None,
            capacity: None,
            ca_pem: None,
        }];
        let remote = replication_sources(
            &row,
            &[replica(1, None), replica(2, Some("nd-other"))],
            &nodes,
            &net,
        );
        assert_eq!(remote, vec!["10.42.0.4/32", "10.42.2.1/32"]);

        // A standby *here* streams from its own bridge address, so the
        // whole subnet is needed — the gateway alone would refuse it.
        let local = replication_sources(&row, &[replica(1, None), replica(2, None)], &[], &net);
        assert_eq!(local, vec!["10.42.2.0/24", "10.42.2.1/32"]);
    }

    /// A rotated log belongs to its container, and an orphan's whole
    /// history has to be reportable.
    ///
    /// `foo.log.2` does not end in `.log`, so stripping that suffix
    /// failed and the file was invisible here — while `logs::discard`
    /// only removed the live one. Between them nothing could see or
    /// remove a rotated log, which is how a file becomes immortal.
    ///
    /// And the second half matters as much: a replica is `web.2`, whose
    /// live log is `web.2.log`. Reading that as a generation of `web`
    /// would report a running copy's log as rubbish.
    #[test]
    fn a_rotated_log_is_reported_with_its_container_and_a_replica_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let logs = dir.path().join("logs");
        std::fs::create_dir_all(&logs).expect("mkdir");

        // A container nothing claims, with a rotated generation.
        std::fs::write(logs.join("gone.web.log"), "x").expect("write");
        std::fs::write(logs.join("gone.web.log.2"), "x").expect("write");
        // And a claimed replica whose id ends in a number.
        std::fs::write(logs.join("shop.web.2.log"), "x").expect("write");

        let found = Deployer::leftovers(
            dir.path(),
            &[Claim {
                container: "shop.web.2".into(),
                service: "svc-web".into(),
                managed: false,
            }],
        );
        let names: Vec<String> = found
            .iter()
            .map(|(_, path)| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();

        assert!(names.contains(&"gone.web.log".to_string()), "{names:?}");
        assert!(
            names.contains(&"gone.web.log.2".to_string()),
            "the rotated one is reported too: {names:?}"
        );
        assert!(
            !names.contains(&"shop.web.2.log".to_string()),
            "a claimed replica's log is not rubbish: {names:?}"
        );
    }

    /// An archive outlives its database on purpose, so nothing else would
    /// ever say it is there: node-0's predecessor archive sat in `wal/`
    /// with no page, no `doctor` line and no `clean` able to see it.
    #[test]
    fn an_archive_no_service_here_claims_is_reported_and_a_claimed_one_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        for name in ["svc-orders", "svc-gone", "shop.orders"] {
            std::fs::create_dir_all(dir.path().join("wal").join(name)).expect("mkdir");
        }

        let found = Deployer::leftovers(
            dir.path(),
            &[Claim {
                container: "shop.orders".into(),
                service: "svc-orders".into(),
                managed: true,
            }],
        );
        let archives: Vec<String> = found
            .iter()
            .filter(|(kind, _)| *kind == "archive")
            .map(|(_, path)| path.file_name().unwrap().to_string_lossy().to_string())
            .collect();

        assert_eq!(
            archives,
            vec!["shop.orders".to_string(), "svc-gone".to_string()],
            "a deleted database's, and one still named after its container, and not the live one"
        );
    }

    fn port(container_port: u16, hostname: Option<&str>) -> Port {
        Port {
            id: format!("prt-{container_port}"),
            service_id: "svc-1".into(),
            container_port,
            host_port: None,
            hostname: hostname.map(str::to_string),
        }
    }

    /// The site's port, not the admin one — and the lowest declared
    /// when nothing serves a site.
    #[test]
    fn the_port_a_container_is_told_to_bind_is_the_one_that_serves() {
        assert_eq!(
            primary_port(&[port(9000, None), port(3000, Some("app.example.com"))]),
            Some(3000)
        );
        assert_eq!(
            primary_port(&[port(9000, None), port(3000, None)]),
            Some(3000)
        );
        assert_eq!(primary_port(&[]), None);
    }

    /// A service, a node that has agreed to run containers for us, and a
    /// copy placed there.
    pub(super) async fn placed_elsewhere() -> (SqliteDatabase, Project, Service) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shared")
            .await
            .expect("project");
        let service = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "web",
            "registry.example/web@sha256:abc",
            &[],
        )
        .await
        .expect("service");

        crate::infra::network::save(
            &database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-far".into(),
                name: "far.example".into(),
                kind: crate::infra::network::Kind::Private,
                overlay_ip: Some("10.42.0.9".into()),
                public_key: None,
                endpoint: None,
                allows: vec![crate::domain::values::capability::Capability::Host],
                ca_pem: None,
                last_seen_at: None,
                is_self: false,
            },
        )
        .await
        .expect("node");

        // Creating a service already places its first copy here, so this
        // moves that one rather than adding a second in the same slot.
        let here = replicas::of_service(&database, &service.id)
            .await
            .expect("replicas")
            .pop()
            .expect("a service is created with one copy");
        replicas::move_to(&database, &here.id, Some("nd-far"))
            .await
            .expect("moved");
        (database, project, service)
    }

    async fn a_far_node(database: &SqliteDatabase, id: &str, overlay: &str, ca: Option<&str>) {
        crate::infra::network::save(
            database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: id.into(),
                name: format!("{id}.example"),
                kind: crate::infra::network::Kind::Private,
                overlay_ip: Some(overlay.into()),
                public_key: None,
                endpoint: None,
                allows: vec![crate::domain::values::capability::Capability::Store],
                last_seen_at: None,
                is_self: false,
                ca_pem: ca.map(str::to_string),
            },
        )
        .await
        .expect("node");
    }

    /// A database published here whose primary runs elsewhere is carried
    /// to the port that node reported, and only once it has: a forward to
    /// a port nobody bound is a client that hangs. One whose primary runs
    /// here is the portmap plugin's, and forwarding it as well would be two
    /// owners for one port.
    #[tokio::test]
    async fn a_database_published_here_is_carried_to_the_node_running_its_primary() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        a_far_node(&database, "nd-far", "10.42.0.9", None).await;
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let mut published = Vec::new();
        for (name, on) in [("elsewhere", Some("nd-far")), ("here", None)] {
            let (service, _) =
                crate::features::databases::create_database_command::CreateDatabase {
                    project_id: &project.id,
                    name,
                    engine: crate::domain::entities::database::Engine::Postgres,
                    version: "17",
                    memory_limit: 256 * 1024 * 1024,
                    image: None,
                    on,
                    mode: crate::domain::entities::database::Mode::Store,
                }
                .run(&database)
                .await
                .expect("created");
            let port = ports::of_service(&database, &service.id)
                .await
                .expect("ports")
                .pop()
                .expect("its port");
            published.push((
                service,
                ports::set_published(&database, &port.id, true)
                    .await
                    .expect("published")
                    .expect("a host port"),
            ));
        }

        assert!(
            deployer.forwards_wanted().await.expect("read").is_empty(),
            "nothing to carry to before the primary has said where it answers"
        );

        let primary = replicas::in_slot(&database, &published[0].0.id, 1)
            .await
            .expect("query")
            .expect("the primary");
        replicas::set_overlay_port(&database, &primary.id, Some(30005))
            .await
            .expect("what the report wrote");
        assert_eq!(
            deployer.forwards_wanted().await.expect("read"),
            std::collections::BTreeMap::from([(
                published[0].1,
                "10.42.0.9:30005".parse().expect("address")
            )])
        );
    }

    /// A service published as raw TCP and placed on a private node is
    /// reached on this node's port, carried to the overlay port that node
    /// reported for that container port. A devbox on a private node
    /// answered HTTPS through node-0 and nothing at all on its published
    /// SSH port.
    #[tokio::test]
    async fn a_service_published_here_is_carried_to_its_copy_elsewhere() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        a_far_node(&database, "nd-far", "10.42.0.9", None).await;
        let project = crate::infra::repositories::projects::create(&database, "lab")
            .await
            .expect("project");
        let service = services::create(
            &database,
            &project.id,
            "devbox",
            "registry.example/devbox:1",
            &[],
        )
        .await
        .expect("service");
        let ssh = ports::create(&database, &service.id, 2222, true, None, &[])
            .await
            .expect("ssh");
        ports::create(
            &database,
            &service.id,
            3000,
            false,
            Some("devbox.example.com"),
            &[],
        )
        .await
        .expect("https");
        let published = ssh.host_port.expect("a host port");
        let copy = replicas::in_slot(&database, &service.id, 1)
            .await
            .expect("query")
            .expect("its copy");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        assert!(
            deployer.forwards_wanted().await.expect("read").is_empty(),
            "a copy here is the portmap plugin's"
        );

        replicas::move_to(&database, &copy.id, Some("nd-far"))
            .await
            .expect("moved");
        replicas::set_overlay_port(&database, &copy.id, Some(30001))
            .await
            .expect("an older node's report");
        assert!(
            deployer.forwards_wanted().await.expect("read").is_empty(),
            "one overlay port reaches the first named port, not SSH"
        );

        replicas::set_overlay_ports(
            &database,
            &copy.id,
            &std::collections::BTreeMap::from([(3000, 30001), (2222, 30002)]),
        )
        .await
        .expect("the report");
        assert_eq!(
            deployer.forwards_wanted().await.expect("read"),
            std::collections::BTreeMap::from([(
                published,
                "10.42.0.9:30002".parse().expect("address")
            )])
        );
    }

    /// What a container's ports are written as on its label is what a boot
    /// compares, so a release that spelled it another way would replace
    /// every container on the node at its first start.
    #[tokio::test]
    async fn a_copys_ports_are_written_on_it_as_they_always_were() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        let mut me = crate::infra::network::me(&database)
            .await
            .expect("query")
            .expect("there");
        me.overlay_ip = Some("10.42.0.1".into());
        crate::infra::network::save(&database, &me)
            .await
            .expect("saved");
        let project = crate::infra::repositories::projects::create(&database, "lab")
            .await
            .expect("project");
        let service = services::create(
            &database,
            &project.id,
            "devbox",
            "registry.example/devbox:1",
            &[],
        )
        .await
        .expect("service");
        let ssh = ports::create(&database, &service.id, 2222, true, None, &[])
            .await
            .expect("ssh")
            .host_port
            .expect("a host port");
        ports::create(
            &database,
            &service.id,
            3000,
            false,
            Some("devbox.example.com"),
            &[],
        )
        .await
        .expect("https");
        replicas::ensure_count(&database, &service.id, 2, None)
            .await
            .expect("a second copy here");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        for slot in [1, 2] {
            let copy = replicas::in_slot(&database, &service.id, slot)
                .await
                .expect("query")
                .expect("there");
            let written = network::render(
                &deployer
                    .published_ports(&service, &copy)
                    .await
                    .expect("ports"),
            );
            let reached = replicas::find(&database, &copy.id)
                .await
                .expect("query")
                .expect("there")
                .overlay_ports[&3000];
            assert_eq!(
                written,
                format!("*:{ssh}->2222,10.42.0.1:{reached}->3000"),
                "slot {slot}"
            );
        }
    }

    /// A database answers on its published port from its primary alone.
    /// A standby given the same port refused the writes sent to it, and on
    /// a node whose primary runs elsewhere it would have answered ahead of
    /// the forward to the primary.
    #[tokio::test]
    async fn a_standby_is_not_given_the_published_port() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let (service, _) = crate::features::databases::create_database_command::CreateDatabase {
            project_id: &project.id,
            name: "orders",
            engine: crate::domain::entities::database::Engine::Postgres,
            version: "17",
            memory_limit: 256 * 1024 * 1024,
            image: None,
            on: None,
            mode: crate::domain::entities::database::Mode::Store,
        }
        .run(&database)
        .await
        .expect("created");
        replicas::ensure_count(&database, &service.id, 2, None)
            .await
            .expect("a standby here");
        let port = ports::of_service(&database, &service.id)
            .await
            .expect("ports")
            .pop()
            .expect("its port");
        let host_port = ports::set_published(&database, &port.id, true)
            .await
            .expect("published")
            .expect("a host port");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        for (slot, answers) in [(1, true), (2, false)] {
            let replica = replicas::in_slot(&database, &service.id, slot)
                .await
                .expect("query")
                .expect("there");
            let mapped = deployer
                .published_ports(&service, &replica)
                .await
                .expect("ports")
                .iter()
                .any(|mapping| mapping.host_port == host_port);
            assert_eq!(mapped, answers, "slot {slot}");
        }
    }

    /// A container another node placed here verifies with that node's
    /// authority too, because that node's databases present what it signed
    /// wherever their primary runs. One of this node's own does not trust a
    /// stranger's authority for nothing.
    #[tokio::test]
    async fn a_container_placed_by_another_node_holds_its_authority_too() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let theirs = "-----BEGIN CERTIFICATE-----\nTHEIRS\n-----END CERTIFICATE-----\n";
        a_far_node(&database, "nd-far", "10.42.0.9", Some(theirs)).await;
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let ours = services::create(
            &database,
            &project.id,
            "web",
            "docker.io/library/nginx:alpine",
            &[],
        )
        .await
        .expect("ours");
        let placed = services::create(
            &database,
            &project.id,
            "api",
            "docker.io/library/nginx:alpine",
            &[],
        )
        .await
        .expect("placed");
        services::set_origin(&database, &placed.id, "nd-far")
            .await
            .expect("origin");
        let placed = services::find(&database, &placed.id)
            .await
            .expect("query")
            .expect("there");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let mine = crate::infra::edge::certs::ca_certificate_pem(&database)
            .await
            .expect("this node's");

        let bundle = deployer.authorities_for(&placed).await.expect("bundle");
        assert!(bundle.contains(mine.trim()), "{bundle}");
        assert!(bundle.contains("THEIRS"), "{bundle}");
        assert_eq!(deployer.authorities_for(&ours).await.expect("own"), mine);
    }

    /// A standby here is started from where the primary said it answers,
    /// which is what a standby on any other node is told.
    #[tokio::test]
    async fn this_node_starts_its_own_standby_from_where_it_would_tell_another_to_follow() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        a_far_node(&database, "nd-far", "10.42.0.9", None).await;
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let (service, _) = crate::features::databases::create_database_command::CreateDatabase {
            project_id: &project.id,
            name: "orders",
            engine: crate::domain::entities::database::Engine::Postgres,
            version: "17",
            memory_limit: 256 * 1024 * 1024,
            image: None,
            on: Some("nd-far"),
            mode: crate::domain::entities::database::Mode::Store,
        }
        .run(&database)
        .await
        .expect("created");
        replicas::ensure_count(&database, &service.id, 2, None)
            .await
            .expect("a standby here");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let said = |deployer: Deployer, project: Project, service: Service| async move {
            match deployer.instruction_here(&project, &service).await {
                Ok(Some(instruction::Said::Database(said))) => said,
                other => panic!("a database's instruction: {other:?}"),
            }
        };

        let before = said(deployer.clone(), project.clone(), service.clone()).await;
        assert_eq!(before.slots, vec![2]);
        assert_eq!(before.primary, "", "nowhere to follow yet");
        assert!(before.replication_from.is_empty());

        let primary = replicas::in_slot(&database, &service.id, 1)
            .await
            .expect("query")
            .expect("the primary");
        replicas::set_overlay_port(&database, &primary.id, Some(30005))
            .await
            .expect("what the report wrote");
        let after = said(deployer, project, service.clone()).await;
        assert_eq!(after.primary, "10.42.0.9:30005");
        assert_eq!(
            instruction::engine(&service.id, None, &after).primary_endpoint,
            Some("10.42.0.9:30005".to_string())
        );
    }

    /// The address of a primary held elsewhere arrives on a report, and it
    /// is what both kinds of standby were waiting for: one on a third node
    /// is told where to follow, and one here that refused to start without
    /// it comes back to be deployed — a failed deployment is not one
    /// `watch` starts again, so nothing else would.
    #[tokio::test]
    async fn the_port_a_primary_elsewhere_reports_reaches_its_standbys() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        let mut me = crate::infra::network::me(&database)
            .await
            .expect("query")
            .expect("there");
        me.overlay_ip = Some("10.42.0.1".into());
        crate::infra::network::save(&database, &me)
            .await
            .expect("saved");
        for (id, overlay) in [("nd-far", "10.42.0.9"), ("nd-third", "10.42.0.7")] {
            crate::infra::network::save(
                &database,
                &crate::infra::network::Node {
                    update_note: None,
                    version: None,
                    wanted_version: None,
                    usage: None,
                    draining_at: None,
                    capacity: None,
                    id: id.into(),
                    name: format!("{id}.example"),
                    kind: crate::infra::network::Kind::Private,
                    overlay_ip: Some(overlay.into()),
                    public_key: None,
                    endpoint: None,
                    allows: vec![crate::domain::values::capability::Capability::Store],
                    last_seen_at: None,
                    is_self: false,
                    ca_pem: None,
                },
            )
            .await
            .expect("node");
        }
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let (service, _) = crate::features::databases::create_database_command::CreateDatabase {
            project_id: &project.id,
            name: "orders",
            engine: crate::domain::entities::database::Engine::Postgres,
            version: "17",
            memory_limit: 256 * 1024 * 1024,
            image: None,
            on: Some("nd-far"),
            mode: crate::domain::entities::database::Mode::Store,
        }
        .run(&database)
        .await
        .expect("created");
        replicas::ensure_count(&database, &service.id, 2, Some("nd-third"))
            .await
            .expect("a standby on a third node");
        replicas::ensure_count(&database, &service.id, 3, None)
            .await
            .expect("a standby here");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let primary = replicas::in_slot(&database, &service.id, 1)
            .await
            .expect("query")
            .expect("the primary");
        replicas::set_overlay_port(&database, &primary.id, Some(30005))
            .await
            .expect("what the report wrote");
        let state = crate::infra::network::api::ReplicaState {
            project: "shop".into(),
            service: "orders".into(),
            slot: 1,
            address: Some("10.88.0.2".into()),
            overlay_port: Some(30005),
            overlay_ports: Default::default(),
            error: None,
            evicted: false,
            memory: None,
            disk: None,
            cpu: None,
            buckets: None,
        };

        assert_eq!(
            deployer.primary_reported("nd-far", &state).await,
            Some(service.id.clone()),
            "the standby here is handed back to be deployed"
        );
        let told = crate::infra::network::errand::waiting(&database, "nd-third")
            .await
            .expect("errands")
            .pop()
            .expect("the standby on the third node was told");
        assert_eq!(
            told.payload["primary"],
            serde_json::json!("10.42.0.9:30005")
        );

        assert_eq!(
            deployer.primary_reported("nd-third", &state).await,
            None,
            "a node not holding the primary does not speak for it"
        );
    }

    /// The overlay is closed to containers, and a standby following a
    /// primary on another node is the one container that dials it. The
    /// rules open that node's address on that port from that project's
    /// bridge, and a standby whose primary is on its own bridge opens
    /// nothing.
    #[tokio::test]
    async fn a_standby_here_may_reach_its_primary_elsewhere_and_nothing_more() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        a_far_node(&database, "nd-far", "10.42.0.9", None).await;
        let made = |project: &'static str, on: Option<&'static str>| {
            let database = database.clone();
            async move {
                let project = crate::infra::repositories::projects::create(&database, project)
                    .await
                    .expect("project");
                let (service, _) =
                    crate::features::databases::create_database_command::CreateDatabase {
                        project_id: &project.id,
                        name: "orders",
                        engine: crate::domain::entities::database::Engine::Postgres,
                        version: "17",
                        memory_limit: 256 * 1024 * 1024,
                        image: None,
                        on,
                        mode: crate::domain::entities::database::Mode::Store,
                    }
                    .run(&database)
                    .await
                    .expect("created");
                replicas::ensure_count(&database, &service.id, 2, None)
                    .await
                    .expect("a standby here");
                let index = crate::infra::repositories::projects::ensure_network_index(
                    &database,
                    &project.id,
                )
                .await
                .expect("a network");
                (service, index)
            }
        };
        let (far, far_index) = made("far", Some("nd-far")).await;
        let (_, near_index) = made("near", None).await;
        let primary = replicas::in_slot(&database, &far.id, 1)
            .await
            .expect("query")
            .expect("the primary");
        replicas::set_overlay_port(&database, &primary.id, Some(30005))
            .await
            .expect("what the report wrote");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let plan = deployer.isolation_plan().await.expect("a plan");

        assert_eq!(plan.bridges, vec![far_index, near_index]);
        assert_eq!(
            plan.followed,
            vec![crate::infra::isolation::Followed {
                index: far_index,
                address: "10.42.0.9".parse().expect("an address"),
                port: 30005,
            }]
        );
    }

    /// **A stop has to travel.** Stopping a service took down the copies
    /// on this node and said nothing to the machines running the others,
    /// so a service the console showed as stopped went on serving traffic
    /// somewhere else. Found by Jorge on the test nodes.
    #[tokio::test]
    async fn stopping_a_service_tells_the_nodes_holding_its_other_copies() {
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        // Through `stop`, not through the dispatcher. The first version of
        // this set the state, re-read the row and handed the fresh struct
        // over — which is the arrangement the code should have made for
        // itself, so it passed while a real stop travelled as
        // `running: true`. Containerd is not here, so the local half
        // fails; the instruction leaves before it.
        let _ = deployer.stop(&project, &service).await;
        assert_eq!(
            services::find(&database, &service.id)
                .await
                .expect("query")
                .expect("there")
                .desired_state,
            DesiredState::Stopped,
            "the intent is written even when the runtime will not answer"
        );

        let waiting = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        assert_eq!(waiting.len(), 1, "the far node was told nothing");
        assert_eq!(waiting[0].payload["running"], serde_json::json!(false));
        assert_eq!(
            waiting[0].payload["slots"],
            serde_json::json!([1]),
            "stopped, and still placed there — `slots: []` would delete it"
        );
    }

    /// The node holding a copy is told what it keeps, so the copy starts on
    /// its own directory there rather than on nothing.
    #[tokio::test]
    async fn a_node_holding_a_copy_is_told_the_volumes_it_keeps() {
        let (database, project, service) = placed_elsewhere().await;
        volumes::create(&database, &service.id, "dev", "/home/dev")
            .await
            .expect("volume");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer
            .tell_holders(&project, &service, Holding::AsPlaced)
            .await;

        let waiting = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        assert_eq!(
            waiting[0].payload["volumes"],
            serde_json::json!([{ "name": "dev", "path": "/home/dev" }])
        );
    }

    /// A copy held for another node is started from what that node said,
    /// not from the rows the saying left: the rows are for this node's
    /// pages, and say only what this version knew how to write.
    #[tokio::test]
    async fn a_held_copy_is_started_from_what_its_owner_said() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shared")
            .await
            .expect("project");
        let service = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "web",
            "registry.example/web@sha256:abc",
            &[],
        )
        .await
        .expect("service");
        services::set_origin(&database, &service.id, "nd-owner")
            .await
            .expect("held");
        let held = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("there");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let by_its_rows = deployer
            .instruction_here(&project, &held)
            .await
            .expect("built")
            .expect("a plain service");
        assert!(!by_its_rows.service(&held).log_timestamps);

        services::set_held(
            &database,
            &service.id,
            &serde_json::json!({
                "project": "shared",
                "service": "web",
                "image": "registry.example/web@sha256:def",
                "registry": "registry.example",
                "log_timestamps": true,
            })
            .to_string(),
        )
        .await
        .expect("kept");
        let said = deployer
            .instruction_here(&project, &held)
            .await
            .expect("read")
            .expect("a plain service");
        let wanted = said.service(&held);
        assert!(wanted.log_timestamps);
        assert_eq!(wanted.image, "registry.example/web@sha256:def");
        assert_eq!(wanted.id, held.id);
    }

    /// Neither travelled: a copy elsewhere wrote no timestamps whatever
    /// the switch said, and kept that node's own budget.
    #[tokio::test]
    async fn a_node_holding_a_copy_is_told_how_its_log_is_kept() {
        let (database, project, service) = placed_elsewhere().await;
        services::set_log_timestamps(&database, &service.id, true)
            .await
            .expect("stamped");
        services::set_log_budget(&database, &service.id, Some(64 << 20))
            .await
            .expect("budget");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer
            .tell_holders(&project, &service, Holding::AsPlaced)
            .await;

        let waiting = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        assert_eq!(
            waiting[0].payload["log_timestamps"],
            serde_json::json!(true)
        );
        assert_eq!(
            waiting[0].payload["log_budget"],
            serde_json::json!(64u64 << 20)
        );
    }

    /// A drain moves copies, and a volume does not move with one: the copy
    /// is named and left where its data is.
    #[tokio::test]
    async fn a_drain_leaves_a_copy_that_keeps_a_volume() {
        let (database, _, service) = placed_elsewhere().await;
        volumes::create(&database, &service.id, "dev", "/home/dev")
            .await
            .expect("volume");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let drained = deployer.drain("nd-far").await;

        assert_eq!(drained.moved, 0);
        assert!(
            drained.refused.iter().any(|why| why.contains("volume")),
            "{:?}",
            drained.refused
        );
        assert!(replicas::of_service(&database, &service.id)
            .await
            .expect("replicas")
            .iter()
            .all(|copy| copy.node_id.as_deref() == Some("nd-far")));
    }

    async fn pushed_twice(database: &SqliteDatabase, service: &Service) {
        services::set_image(database, &service.id, "registry.example/web:latest")
            .await
            .expect("watching a tag");
        let older = releases::record(
            database,
            &service.id,
            "registry.example/web:latest",
            "sha256:older",
            crate::domain::entities::release::Source::Push,
        )
        .await
        .expect("first push");
        releases::mark_deployed(database, &older.id)
            .await
            .expect("deployed");
        releases::record(
            database,
            &service.id,
            "registry.example/web:latest",
            "sha256:newer",
            crate::domain::entities::release::Source::Push,
        )
        .await
        .expect("a second push nobody deployed");
    }

    async fn image_told_to_far(database: &SqliteDatabase) -> Vec<String> {
        crate::infra::network::errand::waiting(database, "nd-far")
            .await
            .expect("errands")
            .into_iter()
            .map(|errand| errand.payload["image"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// A node holding a copy is told the release, not the tag, when the
    /// owner boots.
    ///
    /// The boot's reconcile handed the row to `tell_holders`, so node-0
    /// told node-l1 `nubo-testing:latest` every time it started. node-l1
    /// pulls nothing for a name it already has, and the copy came up older
    /// than the release node-0 was on (Jorge, 2026-11-16).
    #[tokio::test]
    async fn a_node_holding_a_copy_is_told_the_releases_digest_when_the_owner_boots() {
        let (database, _, service) = placed_elsewhere().await;
        pushed_twice(&database, &service).await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer.reconcile().await.expect("reconciled");

        assert_eq!(
            image_told_to_far(&database).await,
            ["registry.example/web@sha256:older"]
        );
    }

    /// A copy elsewhere starts with what the owner resolved: the node
    /// holding it has no groups of its own to read, so a variable the
    /// instruction left out is one its container never gets.
    #[tokio::test]
    async fn a_node_holding_a_copy_is_told_the_variables_of_its_groups() {
        let (database, project, service) = placed_elsewhere().await;
        let smtp = crate::infra::repositories::env_groups::create(
            &database,
            &project.id,
            "smtp",
            &[("SMTP_HOST".to_string(), "mail".to_string())]
                .into_iter()
                .collect(),
        )
        .await
        .expect("group");
        crate::infra::repositories::env_groups::set_for_service(
            &database,
            &service.id,
            std::slice::from_ref(&smtp.id),
        )
        .await
        .expect("joined");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer
            .tell_holders(&project, &service, Holding::AsPlaced)
            .await;

        let sent: Vec<crate::infra::network::errand::Host> =
            crate::infra::network::errand::waiting(&database, "nd-far")
                .await
                .expect("errands")
                .into_iter()
                .map(|errand| serde_json::from_value(errand.payload).expect("a host errand"))
                .collect();
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(
            sent[0].env.get("SMTP_HOST").map(String::as_str),
            Some("mail")
        );
    }

    /// Deploy with no release named runs the current release, not what the
    /// tag points at since.
    ///
    /// With auto-deploy off a push moves the tag and records a release
    /// nobody deployed. Deploy used to run the tag, mark nothing, and the
    /// next restart brought the marked release back: two images, depending
    /// on which door had been used last.
    #[tokio::test]
    async fn deploy_with_no_release_named_runs_the_current_release_not_the_newest_push() {
        let (database, project, service) = placed_elsewhere().await;
        pushed_twice(&database, &service).await;
        let row = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("there");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer.deploy(&project, &row, None).await.expect("told");

        assert_eq!(
            image_told_to_far(&database).await,
            ["registry.example/web@sha256:older"]
        );
    }

    /// What a connection sets is worked out when the service is deployed,
    /// and three things may name one variable. A connection was made for
    /// this service, so it outranks a group several share; what somebody
    /// typed on the service itself is the last word, as it always was.
    #[tokio::test]
    async fn a_connections_variable_is_over_a_groups_and_under_the_services_own() {
        use crate::domain::entities::connection::{Connection, Field};
        use crate::domain::entities::database_user::Access;
        use crate::infra::repositories::{connections, database_users, env_groups};
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let api = services::create(
            &database,
            &project.id,
            "api",
            "registry.example/api:1",
            &[("PGUSER".to_string(), "typed-by-hand".to_string())],
        )
        .await
        .expect("api");
        let (orders, _) = crate::features::databases::create_database_command::CreateDatabase {
            project_id: &project.id,
            name: "orders",
            engine: crate::domain::entities::database::Engine::Postgres,
            version: "17",
            memory_limit: 256 * 1024 * 1024,
            image: None,
            on: None,
            mode: crate::domain::entities::database::Mode::Store,
        }
        .run(&database)
        .await
        .expect("created");
        let group = env_groups::create(
            &database,
            &project.id,
            "db",
            &[
                ("PGDATABASE".to_string(), "from-the-group".to_string()),
                ("ONLY_THE_GROUPS".to_string(), "kept".to_string()),
            ]
            .into_iter()
            .collect(),
        )
        .await
        .expect("group");
        env_groups::set_for_service(&database, &api.id, &[group.id])
            .await
            .expect("taken");
        let user = database_users::create(&database, &orders.id, "svc_api", Access::Read)
            .await
            .expect("user");
        connections::create(
            &database,
            &Connection {
                id: "cn-1".into(),
                service_id: api.id.clone(),
                target_id: orders.id.clone(),
                bucket_id: None,
                database_user_id: Some(user.id),
                bucket_key_id: None,
                variables: Vec::new(),
            },
        )
        .await
        .expect("connected");
        connections::set_variables(
            &database,
            "cn-1",
            &[
                ("PGUSER".to_string(), Field::User),
                ("PGDATABASE".to_string(), Field::Database),
                ("PGPORT".to_string(), Field::Port),
            ],
        )
        .await
        .expect("set");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let said = deployer.said(&project, &api).await.expect("said");
        let held = |name: &str| said.env.get(name).map(String::as_str);
        assert_eq!(held("PGUSER"), Some("typed-by-hand"));
        assert_eq!(held("PGDATABASE"), Some("orders"));
        assert_eq!(held("PGPORT"), Some("5432"));
        assert_eq!(held("ONLY_THE_GROUPS"), Some("kept"));
    }

    /// A stop that arrived while a deployment was pulling took down
    /// nothing — the container did not exist yet — and the deployment then
    /// started it: node-l1 ran `nubo-testing` for hours after node-0 had
    /// stopped it (Jorge, 2026-11-14).
    ///
    /// So a stop takes its turn on the deployment's lock. It answers at
    /// once all the same, because whoever asked is a button or another
    /// node's errand, and a pull can take minutes.
    #[tokio::test]
    async fn a_stop_during_a_deployment_takes_its_turn_after_it_without_waiting_for_it() {
        use wabot::async_jobs::Locker;
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let deploying = deploy_lock().acquire(&service.id).await;

        let answered = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            deployer.stop(&project, &service),
        )
        .await
        .expect("the stop waited for the deployment");
        assert!(answered.is_ok(), "{answered:?}");
        assert_eq!(
            services::find(&database, &service.id)
                .await
                .expect("query")
                .expect("there")
                .desired_state,
            DesiredState::Stopped,
        );
        let told = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        assert_eq!(
            told.len(),
            1,
            "the other nodes are told before the turn comes"
        );
        assert_eq!(told[0].payload["running"], serde_json::json!(false));

        // The lock is fair: what a deployment lets go of goes to whoever
        // was waiting, so a stop queued behind it is the next to hold it.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        drop(deploying);
        assert!(
            deploy_lock().try_acquire(&service.id).await.is_none(),
            "nothing was waiting to take the copies down after the deployment"
        );
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            deploy_lock().acquire(&service.id),
        )
        .await
        .expect("the stop that waited never let go");
    }

    /// A deployment waiting behind another for the service's lock was
    /// asked for before a stop that came while it waited, and then started
    /// the service anyway: it set `running` once it had the lock and told
    /// the other nodes so. Asking whether it was stopped before taking its
    /// turn is asking too early.
    #[tokio::test]
    async fn a_deployment_queued_behind_another_does_not_start_what_was_stopped_while_it_waited() {
        use wabot::async_jobs::Locker;
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let deploying = deploy_lock().acquire(&service.id).await;
        let queued = tokio::spawn({
            let (deployer, project, service) = (deployer.clone(), project.clone(), service.clone());
            let asked_at = crate::infra::clock::distinct_now_ms();
            async move { deployer.deploy(&project, &service, Some(asked_at)).await }
        });
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }

        deployer.stop(&project, &service).await.expect("stopped");
        drop(deploying);
        let deployed = tokio::time::timeout(std::time::Duration::from_secs(5), queued)
            .await
            .expect("the queued deployment never had its turn")
            .expect("joined");

        assert!(matches!(deployed, Ok(None)), "{deployed:?}");
        assert_eq!(
            services::find(&database, &service.id)
                .await
                .expect("query")
                .expect("there")
                .desired_state,
            DesiredState::Stopped,
        );
        let told = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        assert!(
            told.iter()
                .all(|errand| errand.payload["running"] == serde_json::json!(false)),
            "the far node was told to run it again: {:?}",
            told.iter()
                .map(|errand| &errand.payload)
                .collect::<Vec<_>>()
        );
    }

    /// Deleting a service has to reach the machines running its copies,
    /// and it is the one instruction with no second chance.
    ///
    /// Everything else in this file is recomputed at the next boot from
    /// rows that are still here. After a deletion there are none, so a
    /// copy this never reached would go on running somewhere else with
    /// nobody left to contradict it — which is why the withdrawal leaves
    /// before the rows do, and why it is `slots: []` rather than a stop:
    /// "stop and keep it" is the opposite of what a deletion means.
    #[tokio::test]
    async fn deleting_a_service_tells_the_holders_to_let_it_go() {
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        // Through `tear_down`, which is what the delete handler calls, and
        // whose local half needs a containerd that is not here.
        let _torn = deployer.tear_down(&project, &service).await;

        let waiting = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        let told = waiting.last().expect("the far node was told nothing");
        assert_eq!(
            told.payload["slots"],
            serde_json::json!([]),
            "a deletion is not a stop: nothing is left to hold"
        );
        assert_eq!(told.payload["running"], serde_json::json!(false));
    }

    /// The watch started a copy that was being deleted, in the second
    /// between its container going and its rows going, and left a
    /// container nothing claims — on the VM node, 2026-11-20. A teardown
    /// keeps the service from the watch until whoever deletes lets go.
    #[tokio::test]
    async fn a_service_being_torn_down_is_not_the_watchs_until_its_rows_are_gone() {
        use wabot::async_jobs::Locker;
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let torn = deployer.tear_down(&project, &service).await;
        assert!(
            deploy_lock().try_acquire(&service.id).await.is_none(),
            "the watch could take the service while its rows were still there"
        );
        drop(torn);
        assert!(deploy_lock().try_acquire(&service.id).await.is_some());
    }

    /// A managed database owned here, with a standby on a node that has
    /// agreed to keep data, and this node on the overlay so the errand can
    /// say where the primary answers.
    /// What the last edge errand queued for `node` said.
    async fn last_edge(
        database: &SqliteDatabase,
        node: &str,
    ) -> crate::infra::network::errand::Edge {
        let errands = crate::infra::network::errand::waiting(database, node)
            .await
            .expect("errands");
        let edge = errands
            .into_iter()
            .rev()
            .find(|errand| errand.kind == crate::infra::network::errand::Kind::Edge)
            .expect("an edge errand");
        serde_json::from_value(edge.payload).expect("an edge payload")
    }

    /// An edge older than allowlists does not read the list and would
    /// serve the name to everyone, so a restricted name is taken from it
    /// rather than sent. Once it reports a version that reads the list it
    /// is sent with it; and a name open to everyone loses nothing on an
    /// old edge, so it is sent there as before.
    #[tokio::test]
    async fn a_restricted_name_is_sent_only_to_an_edge_that_reads_the_list() {
        use crate::domain::values::allowlist::{Allowlist, Door};
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        let mut edge = crate::infra::network::Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: "nd-edge".into(),
            name: "edge.example".into(),
            kind: crate::infra::network::Kind::Public,
            endpoint: Some("edge.example:443".into()),
            public_key: Some("0hEr0DzTvMDTRfPPmYFCVCQ1cA0nnUnP+2fFqZBBBGQ=".into()),
            overlay_ip: Some("10.42.0.9".into()),
            is_self: false,
            last_seen_at: None,
            allows: vec![crate::domain::values::capability::Capability::Edge],
            ca_pem: None,
        };
        crate::infra::network::save(&database, &edge)
            .await
            .expect("the edge");
        let project = crate::infra::repositories::projects::create(&database, "demo")
            .await
            .expect("project");
        let service = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "web",
            "docker.io/library/nginx:alpine",
            &[],
        )
        .await
        .expect("service");
        ports::create(
            &database,
            &service.id,
            80,
            false,
            Some("web.example.com"),
            &["nd-edge".to_string()],
        )
        .await
        .expect("port");
        let door = Door::Service(service.id.clone());
        crate::infra::repositories::allowlists::set(
            &database,
            &door,
            &Allowlist::parse("203.0.113.5 office").expect("parsed"),
        )
        .await
        .expect("set");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer.tell_edges(&service).await;
        let told = last_edge(&database, "nd-edge").await;
        assert_eq!(told.allowed, None, "withdrawn: {told:?}");
        assert!(told.upstreams.is_empty());

        edge.version = Some("0.35.0".into());
        crate::infra::network::save(&database, &edge)
            .await
            .expect("updated");
        deployer.tell_edges(&service).await;
        assert_eq!(
            last_edge(&database, "nd-edge").await.allowed,
            Some(vec!["203.0.113.5".to_string()])
        );

        edge.version = None;
        crate::infra::network::save(&database, &edge)
            .await
            .expect("an older one");
        crate::infra::repositories::allowlists::set(&database, &door, &Allowlist::everyone())
            .await
            .expect("set");
        deployer.tell_edges(&service).await;
        assert_eq!(
            last_edge(&database, "nd-edge").await.allowed,
            Some(vec!["0.0.0.0/0".to_string(), "::/0".to_string()])
        );
    }

    #[test]
    fn only_a_version_that_reads_allowlists_is_taken_for_one() {
        use crate::infra::network::errand::reads_allowlists;
        assert!(reads_allowlists(Some("0.35.0")));
        assert!(reads_allowlists(Some("v1.0.0")));
        assert!(!reads_allowlists(Some("0.34.9")));
        assert!(!reads_allowlists(None));
        assert!(!reads_allowlists(Some("main")));
    }

    async fn database_with_a_standby_elsewhere() -> (SqliteDatabase, Project, Service) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "db-test")
            .await
            .expect("project");
        let (service, _) = crate::features::databases::create_database_command::CreateDatabase {
            project_id: &project.id,
            name: "orders",
            engine: crate::domain::entities::database::Engine::Postgres,
            version: "17",
            memory_limit: 256 * 1024 * 1024,
            image: None,
            on: None,
            mode: crate::domain::entities::database::Mode::Store,
        }
        .run(&database)
        .await
        .expect("created");

        // This node, on the overlay: the errand carries where the primary
        // answers, and that is this node's address and a port bound to it.
        crate::infra::network::ensure_self(&database, &crate::infra::config::Config::default())
            .await
            .expect("self");
        let mut me = crate::infra::network::me(&database)
            .await
            .expect("query")
            .expect("there");
        me.overlay_ip = Some("10.42.0.1".into());
        crate::infra::network::save(&database, &me)
            .await
            .expect("saved");

        let here = replicas::of_service(&database, &service.id)
            .await
            .expect("replicas")
            .pop()
            .expect("a database is created with its primary");
        replicas::ensure_overlay_port(&database, &here.id)
            .await
            .expect("port");

        // And a node that agreed to keep data, holding the standby.
        crate::infra::network::save(
            &database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-far".into(),
                name: "far.example".into(),
                kind: crate::infra::network::Kind::Private,
                overlay_ip: Some("10.42.0.9".into()),
                public_key: None,
                endpoint: None,
                allows: vec![crate::domain::values::capability::Capability::Store],
                ca_pem: None,
                last_seen_at: None,
                is_self: false,
            },
        )
        .await
        .expect("node");
        replicas::place(&database, &service.id, Some("nd-far"), 3)
            .await
            .expect("placed");
        (database, project, service)
    }

    async fn last_database(
        database: &SqliteDatabase,
        node: &str,
    ) -> crate::infra::network::errand::Database {
        let told = crate::infra::network::errand::waiting(database, node)
            .await
            .expect("errands")
            .into_iter()
            .rfind(|errand| errand.kind == crate::infra::network::errand::Kind::Database)
            .expect("a database errand");
        serde_json::from_value(told.payload).expect("a database payload")
    }

    /// None of these travelled for a database: its copy on another node
    /// ran under the half core its row was born with whatever its owner
    /// set, wrote no timestamps, kept that node's own log budget, and was
    /// never reached by Deploy.
    #[tokio::test]
    async fn a_node_holding_a_database_is_told_its_ceilings_its_log_and_to_start_again() {
        let (database, _, service) = database_with_a_standby_elsewhere().await;
        services::set_cpu_limit(&database, &service.id, Some(2000))
            .await
            .expect("cpu");
        services::set_disk_limit(&database, &service.id, Some(1 << 30))
            .await
            .expect("disk");
        services::set_log_timestamps(&database, &service.id, true)
            .await
            .expect("stamped");
        services::set_log_budget(&database, &service.id, Some(64 << 20))
            .await
            .expect("budget");
        services::set_afresh_at(&database, &service.id, 1_700_000_000_000)
            .await
            .expect("asked to start again");
        let stored = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("there");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer.dispatch_standbys(&stored).await;

        let told = last_database(&database, "nd-far").await;
        assert_eq!(told.cpu_millicores, Some(2000));
        assert_eq!(told.disk_limit, Some(1 << 30));
        assert!(told.log_timestamps);
        assert_eq!(told.log_budget, Some(64 << 20));
        assert_eq!(told.afresh_since, Some(1_700_000_000_000));
    }

    /// The owner worked out from its rows who may follow its primary, and
    /// a node holding one for it was told. It starts its own from what it
    /// would tell that node now, and the file Postgres reads comes out the
    /// same as it did from the rows.
    #[tokio::test]
    async fn this_node_starts_its_own_primary_from_what_it_would_tell_a_node_holding_it() {
        let (database, project, service) = database_with_a_standby_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let Some(instruction::Said::Database(said)) = deployer
            .instruction_here(&project, &service)
            .await
            .expect("built")
        else {
            panic!("a database's instruction");
        };
        assert_eq!(said.slots, vec![1]);
        assert_eq!(said.primary, "", "a primary follows nobody");
        assert_eq!(said.replication_from, vec!["10.42.0.9/32".to_string()]);

        let row = databases::of_service(&database, &service.id)
            .await
            .expect("query")
            .expect("its engine");
        let instructed = instruction::engine(&service.id, Some(&row), &said);
        let placements = replicas::of_service(&database, &service.id)
            .await
            .expect("copies");
        let nodes = crate::infra::network::all(&database).await.expect("nodes");
        let net = ProjectNetwork::new(
            crate::infra::repositories::projects::ensure_network_index(&database, &project.id)
                .await
                .expect("index"),
        )
        .expect("network");
        assert_eq!(
            replication_sources(&instructed, &placements, &nodes, &net),
            replication_sources(&row, &placements, &nodes, &net)
        );
        assert!(
            replication_sources(&instructed, &placements, &nodes, &net)
                .contains(&"10.42.0.9/32".to_string()),
            "the node holding the standby"
        );
    }

    /// A database is told by the other dispatcher, and stopping one has to
    /// reach it.
    ///
    /// This is the test that was missing. The `running` field, the payload
    /// that carries it and the far node's handling of it all shipped
    /// together — and nothing called `dispatch_standbys` on the way out of
    /// `stop`, so Jorge stopped a database from the console and the standby
    /// on the other machine went on following it. `tell_holders` declines a
    /// managed kind at its first line, which is correct and was the whole
    /// of the coverage.
    ///
    /// It runs `stop` rather than the dispatcher directly: what was wrong
    /// was the wiring, and a test of the dispatcher would have passed
    /// before the fix. Containerd is not here, so the local half fails —
    /// which is why the dispatch happens before it, and asserting on the
    /// errand is asserting exactly that.
    #[tokio::test]
    async fn stopping_a_database_tells_the_node_holding_its_standby() {
        let (database, project, service) = database_with_a_standby_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        // The local half needs containerd and there is none here. What is
        // being pinned is what left this node before that.
        let _ = deployer.stop(&project, &service).await;

        let waiting = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands");
        let stop = waiting
            .iter()
            .find(|errand| errand.kind == crate::infra::network::errand::Kind::Database)
            .expect("the node holding the standby was told nothing");
        assert_eq!(stop.payload["running"], serde_json::json!(false));
        assert_eq!(
            stop.payload["slots"],
            serde_json::json!([3]),
            "stopped, and still held — the volume stays where it is"
        );
    }

    /// And deleting one says the other thing: nothing left to hold, which
    /// is what lets the far node take the copy off its own disk. A stop
    /// would leave it there for ever, following a primary that no longer
    /// exists.
    #[tokio::test]
    async fn deleting_a_database_tells_the_holder_to_let_the_copy_go() {
        let (database, project, service) = database_with_a_standby_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let _torn = deployer.tear_down(&project, &service).await;

        let told = crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands")
            .into_iter()
            .rfind(|errand| errand.kind == crate::infra::network::errand::Kind::Database)
            .expect("the node holding the standby was told nothing");
        assert_eq!(told.payload["slots"], serde_json::json!([]));
        assert_eq!(told.payload["running"], serde_json::json!(false));
    }

    /// **A ceiling is a reservation**, so a node counts what it has
    /// promised and refuses to promise more.
    ///
    /// Three claims, and the middle one is the trap. The count must
    /// exclude what *this* service already holds: counting it means a
    /// ceiling refused by its own current value — a form somebody can
    /// set once and never change their mind in, which is worse than no
    /// check because it looks like a rule.
    ///
    /// And per copy, because a service with three replicas here costs
    /// three times its ceiling. That is what it actually costs.
    #[test]
    fn a_node_refuses_to_promise_more_than_it_has() {
        let gb = 1024 * 1024 * 1024;
        let say = |bytes| crate::infra::node::memory::human(bytes);
        let empty = Room {
            allocatable: 4 * gb,
            known: true,
            committed: 0,
            held: 0,
        };

        assert_eq!(
            fits(empty, gb, 1, "this node", say),
            None,
            "nothing promised yet"
        );
        assert!(
            fits(empty, 5 * gb, 1, "this node", say).is_some(),
            "more than the machine has"
        );

        // Three copies of 2 GB is 6, which does not fit in 4.
        assert!(fits(empty, 2 * gb, 3, "this node", say).is_some());
        assert_eq!(
            fits(empty, gb, 3, "this node", say),
            None,
            "and three of 1 GB does"
        );

        // Holding 1 GB and asking for the same again: its own ceiling
        // must not count against it.
        let holding = Room {
            committed: gb,
            held: gb,
            ..empty
        };
        assert_eq!(fits(holding, gb, 1, "this node", say), None);
        assert_eq!(
            fits(holding, 4 * gb, 1, "this node", say),
            None,
            "and it may grow"
        );
        assert!(
            fits(holding, 5 * gb, 1, "this node", say).is_some(),
            "up to the machine"
        );

        // Somebody else's 3 GB is not this service's to spend.
        let crowded = Room {
            committed: 3 * gb + gb,
            held: gb,
            ..empty
        };
        assert_eq!(fits(crowded, gb, 1, "this node", say), None);
        let refusal = fits(crowded, 2 * gb, 1, "this node", say).expect("refused");
        // With the numbers in it: "refused" alone is a form somebody
        // fights with by trying smaller values.
        assert!(refusal.contains("4.0 GB to promise"), "{refusal}");
        assert!(refusal.contains("3.0 GB is already promised"), "{refusal}");
    }

    /// A node that cannot measure itself must not stop somebody setting
    /// a limit.
    ///
    /// The first version had no such case and refused *everything* on
    /// any machine whose total it could not read — found by running the
    /// test above on a laptop with no `/proc/meminfo`, where
    /// `allocatable` came out nought and every ceiling was too big for
    /// it. A reserve you cannot measure is not one you can hold back,
    /// and a rule made of a missing number is not a rule.
    #[test]
    fn what_cannot_be_measured_is_not_enforced() {
        let unknown = Room {
            allocatable: 0,
            known: false,
            committed: 0,
            held: 0,
        };
        assert_eq!(
            fits(
                unknown,
                1024 * 1024 * 1024 * 1024,
                99,
                "this node",
                crate::infra::node::memory::human
            ),
            None,
            "an unreadable machine does not get to refuse"
        );

        // Nought that *was* read is a different answer: a machine with
        // nothing left to promise refuses, and says so.
        let full = Room {
            known: true,
            ..unknown
        };
        assert!(fits(full, 1, 1, "this node", crate::infra::node::memory::human).is_some());
    }

    /// Shipped in 0.42.0: a node promised past what it has refused every
    /// ceiling, lowered ones too, because the sum after still did not fit
    /// — and its page told somebody to lower one. node-0 would have been
    /// that node on its first start.
    #[test]
    fn a_promise_that_does_not_grow_is_never_refused() {
        let gb = 1024 * 1024 * 1024;
        let say = |bytes| crate::infra::node::memory::human(bytes);
        let over = Room {
            allocatable: 4 * gb,
            known: true,
            committed: 6 * gb,
            held: 2 * gb,
        };

        assert_eq!(fits(over, gb, 1, "this node", say), None, "lowered");
        assert_eq!(fits(over, 2 * gb, 1, "this node", say), None, "kept");
        assert!(
            fits(over, 3 * gb, 1, "this node", say).is_some(),
            "raised is still a promise"
        );

        // Two copies of 1 GB held: the same two are the same promise, and a
        // third is a new one.
        let two = Room {
            committed: 4 * gb,
            held: 2 * gb,
            ..over
        };
        assert_eq!(fits(two, gb, 2, "this node", say), None);
        assert!(fits(two, gb, 3, "this node", say).is_some());
    }

    async fn reported_by(database: &SqliteDatabase, id: &str, allocatable: u64, committed: u64) {
        crate::infra::network::save(
            database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: Some(crate::infra::network::Capacity {
                    memory_allocatable: allocatable,
                    memory_committed: committed,
                    cpu_allocatable: 1_000,
                    cpu_committed: 0,
                    unbounded: 0,
                }),
                id: id.into(),
                name: format!("{id}.example"),
                kind: crate::infra::network::Kind::Private,
                endpoint: None,
                public_key: Some("k".into()),
                overlay_ip: Some("10.42.0.7".into()),
                is_self: false,
                last_seen_at: None,
                allows: vec![crate::domain::values::capability::Capability::Host],
                ca_pem: None,
            },
        )
        .await
        .expect("node");
    }

    async fn a_service_whose_copy_runs_on(
        database: &SqliteDatabase,
        node: &str,
    ) -> (Project, Service, Deployer) {
        let project = crate::infra::repositories::projects::create(database, "shared")
            .await
            .expect("project");
        let service = services::create(
            database,
            &project.id,
            "web",
            "docker.io/library/img@sha256:a",
            &[],
        )
        .await
        .expect("service");
        let copy = replicas::of_service(database, &service.id)
            .await
            .expect("copies")
            .remove(0);
        replicas::move_to(database, &copy.id, Some(node))
            .await
            .expect("moved");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        (project, service, deployer)
    }

    /// Stopping takes a service's copies to none (Jorge, 2026-11-18), so
    /// what it promised this node is this node's again.
    #[tokio::test]
    async fn a_stopped_service_holds_nothing_on_its_node() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shared")
            .await
            .expect("project");
        let service = services::create(
            &database,
            &project.id,
            "web",
            "docker.io/library/img@sha256:a",
            &[],
        )
        .await
        .expect("service");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let born = crate::domain::policies::presets::DEFAULT_MEMORY;
        assert_eq!(deployer.committed().await.memory, born);
        assert_eq!(deployer.held_here(&service.id).await.memory, born);

        services::set_desired_state(&database, &service.id, DesiredState::Stopped)
            .await
            .expect("stopped");
        assert_eq!(deployer.committed().await, Committed::default());
        assert_eq!(deployer.held_here(&service.id).await, Committed::default());
    }

    /// Shipped in 0.42.0: the resources form asked this node alone, as if
    /// a copy ran here, so a service running only on node-l1 had its
    /// ceiling judged by node-0's memory.
    #[tokio::test]
    async fn a_ceiling_is_asked_of_the_nodes_running_its_copies() {
        let mb = 1024 * 1024;
        let database = crate::infra::db::open_in_memory().await.expect("open");
        reported_by(&database, "nd-l1", 512 * mb, 384 * mb).await;
        let (_, service, deployer) = a_service_whose_copy_runs_on(&database, "nd-l1").await;

        let refusal = deployer
            .room_for_every_copy(&service, Some(512 * mb))
            .await
            .expect("384 there, 128 of it this copy, and 512 asked");
        assert!(refusal.starts_with("nd-l1.example has"), "{refusal}");
        assert!(refusal.contains("256 MB is already promised"), "{refusal}");
        assert_eq!(
            deployer.room_for_every_copy(&service, Some(256 * mb)).await,
            None
        );

        reported_by(&database, "nd-l1", 512 * mb, 700 * mb).await;
        assert_eq!(
            deployer.room_for_every_copy(&service, Some(64 * mb)).await,
            None,
            "lowered on a node promised past what it has"
        );
        assert!(deployer
            .room_for_every_copy(&service, Some(256 * mb))
            .await
            .is_some());
    }

    /// Stopping gave the room back, so starting again asks for it: a node
    /// that filled up meanwhile refuses, with the reason on the row and
    /// the service still stopped.
    #[tokio::test]
    async fn a_stopped_service_starts_again_only_where_there_is_room() {
        let mb = 1024 * 1024;
        let database = crate::infra::db::open_in_memory().await.expect("open");
        reported_by(&database, "nd-l1", 512 * mb, 448 * mb).await;
        let (project, service, deployer) = a_service_whose_copy_runs_on(&database, "nd-l1").await;
        services::set_desired_state(&database, &service.id, DesiredState::Stopped)
            .await
            .expect("stopped");

        let refused = deployer
            .deploy(&project, &service, None)
            .await
            .expect_err("448 promised there and 128 asked of 512");
        assert!(matches!(refused, DeployError::Refused(_)), "{refused}");
        let stored = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("row");
        assert_eq!(stored.desired_state, DesiredState::Stopped);
        assert!(
            stored
                .last_error
                .as_deref()
                .is_some_and(|error| error.starts_with("nd-l1.example has")),
            "{:?}",
            stored.last_error
        );

        let _ = deployer.stop(&project, &service).await;
        let stopped_again = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("row");
        assert_eq!(
            stopped_again.last_error, None,
            "a stop somebody chose is not a start refused"
        );

        let _ = deployer.deploy(&project, &service, None).await;
        reported_by(&database, "nd-l1", 512 * mb, 384 * mb).await;
        deployer
            .deploy(&project, &service, None)
            .await
            .expect("room again, and its node is told to run it");
        let started = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("row");
        assert_eq!(started.desired_state, DesiredState::Running);
        assert_eq!(started.last_error, None, "the refusal went with the start");

        reported_by(&database, "nd-l1", 512 * mb, 700 * mb).await;
        assert_eq!(
            deployer.room_to_start(&project, &service).await,
            None,
            "a service already running promises nothing new"
        );
    }

    /// Two deployments of one service take turns; two services do not.
    ///
    /// **Found on the nodes**, 2026-08-25. `containers::run` removes the
    /// container and its snapshot before creating them, which is right
    /// against one deployment and says nothing about two — the second
    /// reached `Snapshots.Prepare` between the first's remove and its
    /// create, and containerd answered `snapshot "wabot.nginx-2.2":
    /// already exists`. The copy ran the whole time; what it cost was a
    /// red error on the page for the loser of the race.
    ///
    /// No test could have found it: a test deploys once, and there is no
    /// containerd in the harness for the two to collide inside. So this
    /// pins the **lock**, which is the part that is a function of code —
    /// that a deployment holds one and that different services do not
    /// wait on each other.
    #[tokio::test]
    async fn two_deployments_of_one_service_take_turns() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use wabot::async_jobs::Locker;

        let inside = Arc::new(AtomicUsize::new(0));
        let most = Arc::new(AtomicUsize::new(0));

        // Ten at once on one key, ten on another. If the lock held per
        // key, no key ever sees two inside; if it held globally, the two
        // services would take turns as well, which would be the other
        // way of being wrong.
        let mut handles = Vec::new();
        for index in 0..20 {
            let (inside, most) = (inside.clone(), most.clone());
            let key = match index % 2 {
                0 => "svc-one",
                _ => "svc-two",
            };
            handles.push(tokio::spawn(async move {
                let _held = deploy_lock().acquire(key).await;
                let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                tokio::task::yield_now().await;
                inside.fetch_sub(1, Ordering::SeqCst);
            }));
        }
        for handle in handles {
            handle.await.expect("joined");
        }

        // Two at most, and never three: one per service, both at once.
        let seen = most.load(Ordering::SeqCst);
        assert!(
            seen <= 2,
            "{seen} deployments were inside at once — the lock is not per service"
        );
        assert_eq!(
            inside.load(Ordering::SeqCst),
            0,
            "a guard outlived its deployment"
        );
    }

    /// The same arithmetic answers for a machine this one cannot look at.
    ///
    /// **The reason it could not before** was not the sum but where the
    /// numbers came from: `room_for` read this node's meters, so it was
    /// structurally unable to say anything about anywhere else, and no
    /// placement path asked anything at all. A row that reports what it
    /// has left is the missing half, and `fits` needed nothing but a
    /// subject — the sentence used to say "this node has" and mean it.
    #[test]
    fn the_room_on_another_machine_is_read_from_what_it_reported() {
        let mb = 1024 * 1024;
        let one_copy = Committed {
            memory: 128 * mb,
            cpu: 0,
            unbounded: 0,
        };

        let room = |committed: u64| crate::infra::network::Capacity {
            memory_allocatable: 716 * mb,
            memory_committed: committed,
            cpu_allocatable: 750,
            cpu_committed: 0,
            unbounded: 0,
        };

        // Nothing promised there yet, so a 128 MB copy fits.
        assert_eq!(
            Rooms::reported(&room(0), Committed::default()).admits(Some(128 * mb), 1, "alpine"),
            None
        );

        // With 640 MB already undertaken there — 128 of it this very
        // copy — a 640 MB one does not, and the refusal names **that**
        // machine. A sentence saying "this node" would send somebody to
        // the wrong meters.
        let refusal = Rooms::reported(&room(640 * mb), one_copy)
            .admits(Some(640 * mb), 1, "alpine")
            .expect("refused");
        assert!(refusal.starts_with("alpine has"), "{refusal}");
        assert!(refusal.contains("716 MB to promise"), "{refusal}");
        assert!(refusal.contains("512 MB is already promised"), "{refusal}");

        // And its own current ceiling does not count against it: that
        // node holding this very copy at 128 MB may still be asked for
        // 128 MB.
        let holding = crate::infra::network::Capacity {
            memory_committed: 716 * mb,
            ..room(0)
        };
        assert_eq!(
            Rooms::reported(&holding, one_copy).admits(Some(128 * mb), 1, "alpine"),
            None,
            "a ceiling refused by its own current value is not a rule"
        );

        // But one more copy beside it takes nothing back out: 640 there,
        // 128 of it this service's, and a second 128 MB copy is 768.
        // Taking its ceiling back out first is what admitted it.
        assert!(
            Rooms::reported(&room(640 * mb), Committed::default())
                .admits(Some(128 * mb), 1, "alpine")
                .is_some(),
            "a copy that is not there yet is not held"
        );
    }

    /// A node that has said nothing about its room does not get refused.
    ///
    /// The local half of this rule has a test of its own — a machine
    /// whose meters cannot be read must not stop somebody setting a
    /// limit. This is the same rule one hop away, and the reason it has
    /// to be spelled twice: a node running a version older than the
    /// report that carries this reports no room at all, and refusing
    /// every placement onto it would make an upgrade look like a network
    /// that had broken.
    ///
    /// **Not the same question as whether it is worth choosing.** A
    /// planner that picked a machine it knows nothing about would be
    /// guessing; refusing one somebody named by hand is enforcing a rule
    /// made of a missing number. The two answers differ and both are
    /// right.
    #[tokio::test]
    async fn a_node_that_has_not_said_what_it_has_is_not_refused() {
        let deployer = Deployer::new(
            std::sync::Arc::new(crate::infra::db::open_in_memory().await.expect("open")),
            &crate::infra::config::Config::default(),
        );

        let silent = crate::infra::network::Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: "nd-old".into(),
            name: "alpine".into(),
            kind: crate::infra::network::Kind::Private,
            endpoint: None,
            public_key: None,
            overlay_ip: None,
            is_self: false,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: None,
        };
        assert_eq!(
            deployer
                .room_for_one_more(Some(&silent), Some(u64::MAX))
                .await,
            None,
            "a rule made of a missing number is not a rule"
        );
    }

    /// A slot that comes back has to come back empty.
    ///
    /// Taking the copies to one and back to two is what somebody does
    /// with a standby that will not start, and it did nothing: the row
    /// went, the directory stayed, the new row got the same container id
    /// and adopted it — so the second standby was the first one's
    /// failure, exactly. A standby's directory holds a copy of the
    /// primary and nothing of its own, which is what makes deleting it
    /// safe and adopting it wrong.
    #[tokio::test]
    async fn a_standbys_data_goes_when_its_row_does_and_the_primarys_stays() {
        let (database, project, service) = database_with_a_standby_elsewhere().await;
        let node = tempfile::tempdir().expect("tempdir");
        let mut config = crate::infra::config::Config::default();
        config.node.data_dir = node.path().to_path_buf();
        let deployer = Deployer::new(std::sync::Arc::new(database.clone()), &config);

        replicas::ensure_here(&database, &service.id, 2)
            .await
            .expect("a copy here");
        let replica = replicas::in_slot(&database, &service.id, 2)
            .await
            .expect("query")
            .expect("there");
        let (primary, standby) = (
            format!("{}.{}", project.slug, service.slug),
            replica.container_id(&project.slug, &service.slug),
        );
        for id in [&primary, &standby] {
            volumes::ensure(node.path(), id, crate::domain::policies::postgres::VOLUME)
                .expect("volume");
        }

        // Containerd is not here, which is the ordinary case in a test
        // and a real one on a node whose runtime is unwell: the row and
        // the directory go either way.
        deployer
            .forget_replica(&project, &service, &replica)
            .await
            .expect("forgotten");

        assert!(
            !volumes::directory(
                node.path(),
                &standby,
                crate::domain::policies::postgres::VOLUME
            )
            .exists(),
            "the standby's data is gone"
        );
        assert!(
            volumes::directory(
                node.path(),
                &primary,
                crate::domain::policies::postgres::VOLUME
            )
            .exists(),
            "and the primary's is not — that one is the database"
        );
        assert!(
            replicas::in_slot(&database, &service.id, 2)
                .await
                .expect("query")
                .is_none(),
            "and the row went with it"
        );
    }

    /// Running fewer keeps what the copy taken away stored, and its row
    /// goes: a deletion that discarded what the rows named left that
    /// directory behind for good. `walk-three.web.2` outlived its project
    /// on the VM node on 2026-12-22.
    #[tokio::test]
    async fn deleting_a_service_takes_what_a_copy_it_no_longer_has_left_behind() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        let service = services::create(
            &database,
            &project.id,
            "web",
            "docker.io/library/nginx:1",
            &[],
        )
        .await
        .expect("service");
        volumes::create(&database, &service.id, "data", "/data")
            .await
            .expect("volume");
        let node = tempfile::tempdir().expect("tempdir");
        let mut config = crate::infra::config::Config::default();
        config.node.data_dir = node.path().to_path_buf();
        let deployer = Deployer::new(std::sync::Arc::new(database.clone()), &config);

        replicas::ensure_here(&database, &service.id, 2)
            .await
            .expect("a second copy");
        let second = replicas::in_slot(&database, &service.id, 2)
            .await
            .expect("query")
            .expect("there");
        for id in ["shop.web", "shop.web.2", "shop.web-2", "shop.api.2"] {
            volumes::ensure(node.path(), id, "data").expect("volume");
        }
        let kept = |id: &str| volumes::directory(node.path(), id, "data").exists();

        deployer
            .forget_replica(&project, &service, &second)
            .await
            .expect("forgotten");
        assert!(
            kept("shop.web.2"),
            "running fewer is not a deletion: what the copy stored stays"
        );

        deployer.discard_storage(&project, &service).await;

        assert!(!kept("shop.web"), "the copy it has");
        assert!(!kept("shop.web.2"), "and the one it had");
        assert!(
            kept("shop.web-2") && kept("shop.api.2"),
            "and nothing of another service"
        );
    }

    /// Queued only when it differs, because this runs at every boot: the
    /// shape `dispatch_standbys` already uses, and a pass that queued
    /// every time would be a new errand every fifteen seconds.
    #[tokio::test]
    async fn saying_the_same_thing_again_queues_nothing() {
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        deployer
            .tell_holders(&project, &service, Holding::AsPlaced)
            .await;
        deployer
            .tell_holders(&project, &service, Holding::AsPlaced)
            .await;

        assert_eq!(
            crate::infra::network::errand::waiting(&database, "nd-far")
                .await
                .expect("errands")
                .len(),
            1
        );
    }

    /// A node that has taken `host` away is not sent the instruction —
    /// stopping needs the same permission as placing, so it would refuse
    /// it. What that node does instead is throw the copy off itself, at
    /// its own boot, which needs nobody's permission.
    #[tokio::test]
    async fn a_node_that_no_longer_runs_our_containers_is_not_told() {
        let (database, project, service) = placed_elsewhere().await;
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );

        let mut far = crate::infra::network::find(&database, "nd-far")
            .await
            .expect("query")
            .expect("there");
        far.allows = Vec::new();
        crate::infra::network::save(&database, &far)
            .await
            .expect("saved");

        deployer
            .tell_holders(&project, &service, Holding::AsPlaced)
            .await;
        assert!(crate::infra::network::errand::waiting(&database, "nd-far")
            .await
            .expect("errands")
            .is_empty());
    }

    /// **A copy made on another node before its first push is sent
    /// something to pull with.** Derived instructions carried no
    /// credential, trusting the one sent when the copy was placed — and a
    /// service created there with no image yet was never sent one, so its
    /// first push would have reached that node as a 401.
    #[tokio::test]
    async fn the_first_push_to_a_copy_elsewhere_travels_with_a_credential() {
        let (database, project, _) = placed_elsewhere().await;
        crate::infra::node::settings::set_domain(&database, Some("hub.example"))
            .await
            .expect("domain");
        let service = crate::infra::repositories::services::create_on(
            &database,
            &project.id,
            "api",
            "",
            &[],
            Some("nd-far"),
            Default::default(),
        )
        .await
        .expect("made there");
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let pushed = |digest: &str| Service {
            image: format!("hub.example/shared/api@sha256:{digest}"),
            ..service.clone()
        };
        let sent = || async {
            crate::infra::network::errand::waiting(&database, "nd-far")
                .await
                .expect("errands")
                .into_iter()
                .map(|errand| {
                    serde_json::from_value::<crate::infra::network::errand::Host>(errand.payload)
                        .expect("a host errand")
                })
                .collect::<Vec<_>>()
        };

        deployer
            .tell_holders(&project, &pushed("abc"), Holding::AsPlaced)
            .await;
        let first = sent().await;
        assert_eq!(first.len(), 1, "{first:?}");
        assert_eq!(first[0].slots, vec![1]);
        assert!(first[0].secret.is_some(), "nothing to pull it with");

        deployer
            .tell_holders(&project, &pushed("abc"), Holding::AsPlaced)
            .await;
        assert_eq!(
            sent().await.len(),
            1,
            "the same instruction again, only because its credential was new"
        );

        deployer
            .tell_holders(&project, &pushed("def"), Holding::AsPlaced)
            .await;
        let second = sent().await;
        assert_eq!(second.len(), 2);
        assert!(
            second[1].secret.is_none(),
            "that node already pulls from here with this project's token"
        );

        crate::infra::network::errand::queue(
            &database,
            "nd-far",
            crate::infra::network::errand::Kind::Host,
            &serde_json::json!({
                "project": "another", "service": "web", "image": "hub.example/another/web:1",
                "registry": "hub.example", "username": "errand", "secret": "theirs",
                "env": {}, "slots": [1], "running": true,
            }),
        )
        .await
        .expect("another project's placement");
        deployer
            .tell_holders(&project, &pushed("fed"), Holding::AsPlaced)
            .await;
        let third = sent().await;
        assert!(
            third.last().is_some_and(|host| host.secret.is_some()),
            "another project's token replaced this one there, and it pulls nothing of ours"
        );
    }

    /// The other half of that rule: what this node no longer agrees to
    /// run, it throws off — because the owner can no longer be the one to
    /// stop it, and a copy nobody can stop would run for ever.
    #[tokio::test]
    async fn a_copy_this_node_no_longer_agrees_to_run_is_thrown_off() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "theirs")
            .await
            .expect("project");
        let service = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "web",
            "registry.example/web@sha256:abc",
            &[],
        )
        .await
        .expect("service");
        services::set_origin(&database, &service.id, "nd-authority")
            .await
            .expect("origin");
        let replica = replicas::of_service(&database, &service.id)
            .await
            .expect("replicas")
            .pop()
            .expect("a service is created with one copy");

        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        // No grant to that authority at all, which is what revoking one
        // leaves behind.
        deployer.evict_ungranted().await;

        let after = replicas::find(&database, &replica.id)
            .await
            .expect("query")
            .expect("the row is the tombstone");
        assert!(after.evicted(), "it is still claimed as something we run");
        assert_eq!(
            after.last_error.as_deref(),
            Some("this node no longer agrees to run it"),
            "and the row says why"
        );
    }

    /// And it asks about now, not about history: a copy whose authority
    /// still has the grant is left exactly alone.
    #[tokio::test]
    async fn a_copy_this_node_still_agrees_to_run_is_left_alone() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "theirs")
            .await
            .expect("project");
        let service = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "web",
            "registry.example/web@sha256:abc",
            &[],
        )
        .await
        .expect("service");
        services::set_origin(&database, &service.id, "nd-authority")
            .await
            .expect("origin");
        let replica = replicas::of_service(&database, &service.id)
            .await
            .expect("replicas")
            .pop()
            .expect("a service is created with one copy");
        crate::infra::network::capability::grant(
            &database,
            "nd-authority",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");

        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        deployer.evict_ungranted().await;

        assert!(!replicas::find(&database, &replica.id)
            .await
            .expect("query")
            .expect("there")
            .evicted());
    }

    #[test]
    fn a_loopback_stub_is_not_a_nameserver_a_container_can_use() {
        let systemd_stub = "nameserver 127.0.0.53\noptions edns0 trust-ad\nsearch .\n";
        assert!(usable_nameservers(systemd_stub).is_empty());
    }

    #[test]
    fn real_nameservers_come_through_in_order() {
        let contents = "# comment\nnameserver 1.1.1.1\nnameserver 8.8.4.4\nsearch example.com\n";
        assert_eq!(usable_nameservers(contents), ["1.1.1.1", "8.8.4.4"]);
    }

    #[test]
    fn something_that_is_not_an_address_is_not_a_nameserver() {
        assert!(usable_nameservers("nameserver not-an-address").is_empty());
        assert!(usable_nameservers("").is_empty());
    }

    /// A container's bridge is IPv4-only, so an IPv6 resolver is a
    /// resolver that answers for `wget` and not for `nslookup`.
    #[test]
    fn ipv6_resolvers_are_dropped_while_the_bridge_is_ipv4() {
        let host = "nameserver 2a04:3540:53::1\nnameserver 94.237.127.9\n";
        assert_eq!(usable_nameservers(host), ["94.237.127.9"]);
        assert!(usable_nameservers("nameserver ::1").is_empty());
    }
}
