//! What a node does with another node's instruction to run something: a
//! plain service, a database or a store of buckets.
//!
//! Two halves, because the owner runs only the second. *Record* writes
//! what the instruction leaves here: the rows this node's pages and
//! reports read, and the instruction as it arrived. *Converge* makes the
//! machine match. On the owner the rows are where the instruction came
//! from, and recording it there would point the service at a digest
//! instead of the tag it watches, copy every group's variables into it,
//! and delete it when all its copies run elsewhere. So `record` is reached
//! only from the collector, with the node that sent the instruction.

use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::infra::config::Config;
use crate::infra::network::collect;
use crate::infra::network::errand;
use crate::infra::repositories::databases;
use crate::infra::repositories::object_stores;
use crate::infra::repositories::ports;
use crate::infra::repositories::registry_credentials;
use crate::infra::repositories::replicas;
use crate::infra::repositories::services;
use crate::infra::repositories::volumes;
use crate::infra::runtime::images::Credential;

pub struct Held {
    pub project: Project,
    pub service: Service,
}

/// An instruction, and the JSON it arrived as.
///
/// Both, because this version reads only the fields it knows and the node
/// keeps all of them: the next version finds there what this one read
/// past.
pub struct Arrived<T> {
    pub said: T,
    whole: serde_json::Value,
}

impl<T: serde::de::DeserializeOwned> Arrived<T> {
    pub fn read(payload: serde_json::Value, what: &str) -> Result<Self, String> {
        let said = serde_json::from_value(payload.clone())
            .map_err(|error| format!("that is not {what} errand: {error}"))?;
        Ok(Self {
            said,
            whole: payload,
        })
    }
}

impl<T> Arrived<T> {
    /// What is kept: all of it but what is kept once elsewhere, where
    /// whatever uses it reads it.
    pub fn kept_without(&self, elsewhere: &[&str]) -> String {
        let mut whole = self.whole.clone();
        if let Some(fields) = whole.as_object_mut() {
            for name in elsewhere {
                fields.remove(*name);
            }
        }
        whole.to_string()
    }
}

#[cfg(test)]
impl<T: serde::Serialize> From<T> for Arrived<T> {
    fn from(said: T) -> Self {
        Self {
            whole: serde_json::to_value(&said).expect("plain data"),
            said,
        }
    }
}

pub async fn hold(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    from: &str,
    arrived: Arrived<errand::Host>,
) -> Result<(), String> {
    let (running, image) = (arrived.said.running, arrived.said.image.clone());
    match record(database, config, container, from, arrived).await? {
        Some(held) => converge(database, container, &held, &image, running).await,
        None => Ok(()),
    }
}

/// `None` is a service this node no longer holds: the instruction named
/// no slot, and its rows went.
async fn record(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    arrived: Arrived<errand::Host>,
) -> Result<Option<Held>, String> {
    let host = &arrived.said;
    let chosen = |words: Option<Vec<String>>| {
        words
            .map(crate::domain::values::command_line::CommandLine::from_words)
            .transpose()
            .map_err(|error| error.to_string())
    };
    let (entrypoint, command) = (
        chosen(host.entrypoint.clone())?,
        chosen(host.command.clone())?,
    );

    // The credential first: without it the deploy fails at the pull,
    // and the pull is the last thing to run.
    //
    // When there is one. An errand naming a registry that serves
    // anybody — Docker Hub, for every managed database — carries none,
    // and storing an empty one would turn an anonymous pull that works
    // into an authenticated one that does not.
    if let (Some(username), Some(secret)) = (&host.username, &host.secret) {
        registry_credentials::set(
            database,
            &host.registry,
            &Credential {
                username: username.clone(),
                secret: secret.clone(),
                hosts_dir: None,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
        collect::trust_the_authoritys_registry(database, config, authority, &host.registry).await?;
    }

    let project = collect::ensure_project(database, &host.project, authority).await?;

    // Looked up by slug, which is what the row is keyed on — two names
    // that differ only in punctuation are one service, and creating a
    // second would be this errand's retry making a mess.
    let existing = services::in_project(
        database,
        &project.id,
        crate::domain::values::slug::Slug::of(&host.service).as_str(),
    )
    .await
    .map_err(|error| error.to_string())?;

    let service = match existing {
        // Convergent: the same errand twice points one service at the
        // image rather than making a second one beside it.
        Some(service) => {
            services::set_image(database, &service.id, &host.image)
                .await
                .map_err(|error| error.to_string())?;
            services::set_env(database, &service.id, &host.env)
                .await
                .map_err(|error| error.to_string())?;
            service
        }
        None => {
            let env: Vec<(String, String)> = host.env.clone().into_iter().collect();
            let made = crate::infra::repositories::services::create(
                database,
                &project.id,
                &host.service,
                &host.image,
                &env,
            )
            .await
            .map_err(|error| error.to_string())?;
            // Marked before anything else touches it. A service that
            // existed for even a moment without its origin is one this
            // node's console would have offered to edit.
            services::set_origin(database, &made.id, authority)
                .await
                .map_err(|error| error.to_string())?;
            made
        }
    };

    // **Whether this machine can keep the promise**, asked before the
    // ceilings are written so `held` is still what this node had
    // undertaken for this service a moment ago — the same arithmetic the
    // local form does, from the same function.
    //
    // This is the admission that cannot be fooled. The console that
    // placed the copy asks too, against what this node last reported,
    // and that answer is an estimate by construction: it was true when
    // the report was sent. Here the meters are the machine's own.
    //
    // **It refuses taking work on, never putting it down.** An errand
    // with no slots, or one that says stop, is obeyed whatever the
    // numbers say — a full node that could not be emptied is a node with
    // no way out, and this is the shape the edge revocation already
    // taught: consent is for taking work on. `slots` is what to run, so
    // an empty one is a withdrawal.
    if host.running && !host.slots.is_empty() {
        if let Ok(deployer) = container.try_resolve::<crate::infra::deploy::Deployer>() {
            let wanted = host.slots.len() as u64;
            if let Some(refusal) = deployer
                .room_on(None, &service, host.memory_limit, wanted)
                .await
            {
                return Err(refusal);
            }
        }
    }

    // The ceilings the copy runs under, written straight through
    // whatever they say — including `None`, which is the owner clearing
    // one and has to travel like any other change.
    //
    // Before this they did not travel at all: a copy placed here ran
    // with no `memory.max` and no `cpu.max`, able to take this machine,
    // and `committed` could not count what it had never been told about.
    // Written before the replicas, so the copy cannot be reconciled into
    // existence for even a moment without its ceiling.
    services::set_memory_limit(database, &service.id, host.memory_limit)
        .await
        .map_err(|error| error.to_string())?;
    services::set_cpu_limit(database, &service.id, host.cpu_millicores)
        .await
        .map_err(|error| error.to_string())?;
    services::set_disk_limit(database, &service.id, host.disk_limit)
        .await
        .map_err(|error| error.to_string())?;
    services::set_process(database, &service.id, entrypoint.as_ref(), command.as_ref())
        .await
        .map_err(|error| error.to_string())?;
    services::set_log_timestamps(database, &service.id, host.log_timestamps)
        .await
        .map_err(|error| error.to_string())?;
    services::set_log_budget(database, &service.id, host.log_budget)
        .await
        .map_err(|error| error.to_string())?;

    // What the container listens on, so this node has something to
    // bind on its overlay address for the edge that will proxy to it,
    // and for the owner carrying a port it publishes.
    //
    // Not published and with no hostname, and neither is an omission:
    // the name belongs to the node that placed this, and answering for
    // it here would be two nodes claiming one hostname. A published
    // port is the owner's address, and opening it here too would put
    // the copy on a private node's interfaces nobody chose. Reaching
    // this copy goes through the ports its own node opens on the
    // overlay, which is the only address that is unique across nodes.
    let declared = ports::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?;
    let mut wanted: Vec<u16> = host
        .port
        .into_iter()
        .chain(host.ports.iter().copied())
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    for container_port in wanted {
        if !declared
            .iter()
            .any(|port| port.container_port == container_port)
        {
            ports::create(database, &service.id, container_port, false, None, &[])
                .await
                .map_err(|error| error.to_string())?;
        }
    }

    // Before the deployment is queued, which mounts what the rows say.
    keep_volumes(database, &service.id, &host.volumes).await?;

    // Exactly the copies it was told to run, in the service's own
    // numbering — and **only** those. A `host` errand is the whole of
    // what this node runs for that service, not an addition to it:
    // that is what lets the other node move a replica away, or bring
    // it home, and have this one find out. Before this, a copy whose
    // slot stopped being named kept running for ever, invisible from
    // both sides.
    replicas::ensure_slots(database, &service.id, &host.slots)
        .await
        .map_err(|error| error.to_string())?;
    collect::stop_unnamed(database, config, &project, &service, &host.slots).await?;

    // Nothing left to run: the other node has taken the whole service
    // off this machine, so the rows go too. Not a tombstone — an
    // eviction leaves one because the *authority* has to be told, and
    // here the authority is the one that asked.
    if host.slots.is_empty() {
        services::delete(database, &service.id)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }

    services::set_held(
        database,
        &service.id,
        &arrived.kept_without(&["username", "secret"]),
    )
    .await
    .map_err(|error| error.to_string())?;

    Ok(Some(Held { project, service }))
}

/// Whether this machine can keep what an instruction asks of it, asked
/// before the ceilings are written: see the same question in [`record`].
/// Nobody asked it for a database or a store, so one sent to a node was
/// admitted whatever that node had left.
async fn room_for(
    container: &Container,
    service: &Service,
    memory: Option<u64>,
    slots: &[u32],
    running: bool,
) -> Result<(), String> {
    if !running || slots.is_empty() {
        return Ok(());
    }
    let Ok(deployer) = container.try_resolve::<crate::infra::deploy::Deployer>() else {
        return Ok(());
    };
    match deployer
        .room_on(None, service, memory, slots.len() as u64)
        .await
    {
        Some(refusal) => Err(refusal),
        None => Ok(()),
    }
}

/// What an engine's instruction says about its container that a plain
/// service's always did: its ceilings and how its log is kept.
///
/// The CPU ceiling is written only when one is said. An owner older than
/// this says none, and clearing the half core the row was born with would
/// leave the copy with the node's whole share.
async fn keep_settings(
    database: &SqliteDatabase,
    service_id: &str,
    cpu_millicores: Option<u32>,
    disk_limit: Option<u64>,
    log_timestamps: bool,
    log_budget: Option<u64>,
) -> Result<(), String> {
    let refused = |error: crate::domain::errors::PlatformError| error.to_string();
    if cpu_millicores.is_some() {
        services::set_cpu_limit(database, service_id, cpu_millicores)
            .await
            .map_err(refused)?;
    }
    services::set_disk_limit(database, service_id, disk_limit)
        .await
        .map_err(refused)?;
    services::set_log_timestamps(database, service_id, log_timestamps)
        .await
        .map_err(refused)?;
    services::set_log_budget(database, service_id, log_budget)
        .await
        .map_err(refused)
}

/// Hold copies of somebody's database here.
///
/// The same two halves as a plain service's and a different set of rows:
/// a database needs its engine row, its volume and its port before the
/// deploy path will do anything but refuse. Convergent throughout —
/// carried out twice it means what it meant once, and the deployment it
/// queues leaves a copy that already runs what was said.
///
/// **The primary's address is stored, not derived.** This node has no
/// row for the primary and never will; what it has is what it was told.
/// See migration `0031`.
pub async fn database(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    arrived: Arrived<errand::Database>,
) -> Result<(), String> {
    let (running, image) = (arrived.said.running, arrived.said.image.clone());
    match record_database(database, config, container, authority, &arrived).await? {
        Some(held) => converge(database, container, &held, &image, running).await,
        None => Ok(()),
    }
}

async fn record_database(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    arrived: &Arrived<errand::Database>,
) -> Result<Option<Held>, String> {
    let told = &arrived.said;
    let engine = crate::domain::entities::database::Engine::parse(&told.engine);
    if !crate::domain::entities::database::Engine::OFFERED.contains(&engine) {
        return Err(format!(
            "a copy of a {} database is not something this node can hold",
            told.engine
        ));
    }
    let holds_the_primary = told.slots.contains(&told.primary_slot);
    let holds_a_standby = told.slots.iter().any(|slot| *slot != told.primary_slot);
    if !engine.has_standbys() && holds_a_standby {
        return Err(format!(
            "a {} database has no read-only copies to hold",
            engine.label()
        ));
    }
    // Two ways for one instruction to describe a second primary, and both
    // are refused rather than obeyed: two databases taking writes under
    // one name is something nothing downstream could reconcile. A primary
    // told to follow somebody is one; a standby told to follow nobody, on
    // a node not holding the primary, would come up as the other.
    if holds_the_primary && !told.primary.is_empty() {
        return Err(format!(
            "slot {} is the primary's, and a primary follows nobody — this instruction \
             names {} for it to follow",
            told.primary_slot, told.primary
        ));
    }
    if holds_a_standby && !holds_the_primary && told.primary.is_empty() {
        return Err("a read-only copy was sent with no primary to follow".into());
    }
    if let (Some(username), Some(secret)) = (&told.username, &told.secret) {
        registry_credentials::set(
            database,
            &told.registry,
            &Credential {
                username: username.clone(),
                secret: secret.clone(),
                hosts_dir: None,
            },
        )
        .await
        .map_err(|error| error.to_string())?;
        collect::trust_the_authoritys_registry(database, config, authority, &told.registry).await?;
    }

    let project = collect::ensure_project(database, &told.project, authority).await?;
    let slug = crate::domain::values::slug::Slug::of(&told.service);
    let existing = services::in_project(database, &project.id, slug.as_str())
        .await
        .map_err(|error| error.to_string())?;

    let service = match existing {
        Some(service) => {
            services::set_image(database, &service.id, &told.image)
                .await
                .map_err(|error| error.to_string())?;
            service
        }
        None => {
            let made = services::create(database, &project.id, &told.service, &told.image, &[])
                .await
                .map_err(|error| error.to_string())?;
            services::set_origin(database, &made.id, authority)
                .await
                .map_err(|error| error.to_string())?;
            made
        }
    };

    room_for(
        container,
        &service,
        Some(told.memory_limit),
        &told.slots,
        told.running,
    )
    .await?;

    services::set_kind(database, &service.id, engine.kind())
        .await
        .map_err(|error| error.to_string())?;
    services::set_memory_limit(database, &service.id, Some(told.memory_limit))
        .await
        .map_err(|error| error.to_string())?;
    keep_settings(
        database,
        &service.id,
        told.cpu_millicores,
        told.disk_limit,
        told.log_timestamps,
        told.log_budget,
    )
    .await?;
    databases::adopt(database, &service.id, told)
        .await
        .map_err(|error| error.to_string())?;

    // The volume and the port, which the deploy path reads rather than
    // assumes. Both convergent: a second errand finds them there.
    let keeps_data = crate::domain::entities::database::Mode::parse(&told.mode).keeps_data();
    if keeps_data
        && volumes::of_service(database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .is_empty()
    {
        volumes::create(
            database,
            &service.id,
            crate::domain::policies::postgres::VOLUME,
            engine.data_mount(),
        )
        .await
        .map_err(|error| error.to_string())?;
    }
    let declared = ports::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?;
    if declared.is_empty() {
        ports::create(database, &service.id, engine.port(), false, None, &[])
            .await
            .map_err(|error| error.to_string())?;
    }

    replicas::ensure_slots(database, &service.id, &told.slots)
        .await
        .map_err(|error| error.to_string())?;
    collect::stop_unnamed(database, config, &project, &service, &told.slots).await?;

    if told.slots.is_empty() {
        // Nothing left to hold. The rows go, and so does the copy. Safe
        // for a primary held here too, because the owner never moves one:
        // the only instruction that empties the primary's node is the
        // database being deleted, where losing it is what was asked.
        services::delete(database, &service.id)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(None);
    }

    services::set_held(
        database,
        &service.id,
        &arrived.kept_without(&["username", "secret"]),
    )
    .await
    .map_err(|error| error.to_string())?;

    tracing::info!(
        service = %service.slug,
        slots = ?told.slots,
        primary = %told.primary,
        holds_the_primary,
        "an errand asked this node to hold copies of a database"
    );
    Ok(Some(Held { project, service }))
}

/// Keep a store of buckets for the node that owns it.
///
/// **What lands is derived**: the rows say what the owner said, and the
/// next errand replaces them. A change to buckets or keys alone is put
/// into the running Garage, because restarting a store to add a bucket
/// would cut every upload in flight; anything that needs a new container
/// gets a deployment.
pub async fn store(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    arrived: Arrived<errand::Store>,
) -> Result<(), String> {
    let named = (arrived.said.project.clone(), arrived.said.service.clone());
    let held = match record_store(database, config, container, authority, &arrived).await {
        Ok(Some(recorded)) => converge_store(database, container, &arrived.said, recorded).await,
        Ok(None) => Ok(()),
        Err(reason) => Err(reason),
    };
    if let Err(reason) = &held {
        note_on_copies(database, authority, &named.0, &named.1, reason).await;
    }
    held
}

struct RecordedStore {
    held: Held,
    /// What the rows before this instruction say needs a new container,
    /// for a copy started before containers said what they were started
    /// from.
    changed: bool,
    /// The buckets the owner no longer names.
    gone: Vec<String>,
}

async fn record_store(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    arrived: &Arrived<errand::Store>,
) -> Result<Option<RecordedStore>, String> {
    use crate::domain::policies::garage;
    let told = &arrived.said;
    let refused = |error: crate::domain::errors::PlatformError| error.to_string();

    let project = collect::ensure_project(database, &told.project, authority).await?;
    let slug = crate::domain::values::slug::Slug::of(&told.service);
    let existing = services::in_project(database, &project.id, slug.as_str())
        .await
        .map_err(refused)?;

    if told.slots.is_empty() {
        if let Some(service) = existing {
            collect::stop_unnamed(database, config, &project, &service, &[]).await?;
            services::delete(database, &service.id)
                .await
                .map_err(refused)?;
        }
        return Ok(None);
    }
    if !garage::is_rpc_secret(&told.rpc_secret) {
        return Err("that store's secret is not one Garage reads".into());
    }

    let service = match existing {
        Some(service) => service,
        None => {
            let made = services::create(database, &project.id, &told.service, &told.image, &[])
                .await
                .map_err(refused)?;
            services::set_origin(database, &made.id, authority)
                .await
                .map_err(refused)?;
            made
        }
    };
    room_for(
        container,
        &service,
        told.memory_limit,
        &told.slots,
        told.running,
    )
    .await?;

    let changed = service.image != told.image
        || service.kind != crate::domain::entities::service::Kind::Garage
        || service.memory_limit != told.memory_limit
        || told
            .cpu_millicores
            .is_some_and(|said| service.cpu_millicores != Some(said))
        || service.log_timestamps != told.log_timestamps;
    services::set_image(database, &service.id, &told.image)
        .await
        .map_err(refused)?;
    services::set_kind(
        database,
        &service.id,
        crate::domain::entities::service::Kind::Garage,
    )
    .await
    .map_err(refused)?;
    services::set_memory_limit(database, &service.id, told.memory_limit)
        .await
        .map_err(refused)?;
    keep_settings(
        database,
        &service.id,
        told.cpu_millicores,
        told.disk_limit,
        told.log_timestamps,
        told.log_budget,
    )
    .await?;
    let secrets = object_stores::keep(
        database,
        &crate::domain::entities::object_store::ObjectStore {
            service_id: service.id.clone(),
            version: told.version.clone(),
            rpc_secret: told.rpc_secret.clone(),
            admin_token: told.admin_token.clone(),
            domain: told.domain.clone(),
            restored_from: None,
        },
    )
    .await
    .map_err(refused)?;

    if volumes::of_service(database, &service.id)
        .await
        .map_err(refused)?
        .is_empty()
    {
        volumes::create(
            database,
            &service.id,
            garage::DATA_VOLUME,
            garage::DATA_MOUNT,
        )
        .await
        .map_err(refused)?;
    }
    let declared = ports::of_service(database, &service.id)
        .await
        .map_err(refused)?;
    for port in [garage::S3_PORT, garage::WEB_PORT] {
        if !declared.iter().any(|held| held.container_port == port) {
            ports::create(database, &service.id, port, false, None, &[])
                .await
                .map_err(refused)?;
        }
    }

    let gone: Vec<String> = object_stores::buckets(database, &service.id)
        .await
        .map_err(refused)?
        .into_iter()
        .map(|bucket| bucket.name.as_str().to_string())
        .filter(|name| !told.buckets.iter().any(|told| &told.name == name))
        .collect();
    let (buckets, keys) = store_contents(&service.id, told);
    object_stores::replace_contents(database, &service.id, buckets, keys)
        .await
        .map_err(refused)?;

    replicas::ensure_slots(database, &service.id, &told.slots)
        .await
        .map_err(refused)?;
    collect::stop_unnamed(database, config, &project, &service, &told.slots).await?;
    services::set_held(database, &service.id, &arrived.kept_without(&[]))
        .await
        .map_err(refused)?;

    // Checked once the copy's row exists, so the refusal has somewhere to
    // land that travels home: the owner reads it on its own page.
    if told.running && !crate::infra::node::settings::buckets_enabled(database).await {
        return Err(garage::OFF.into());
    }

    Ok(Some(RecordedStore {
        held: Held { project, service },
        changed: changed || secrets,
        gone,
    }))
}

async fn converge_store(
    database: &SqliteDatabase,
    container: &Container,
    told: &errand::Store,
    recorded: RecordedStore,
) -> Result<(), String> {
    let RecordedStore {
        held,
        changed,
        gone,
    } = recorded;
    let deployer = container
        .try_resolve::<crate::infra::deploy::Deployer>()
        .ok();
    if !told.running {
        return match &deployer {
            Some(deployer) => deployer
                .stop(&held.project, &held.service)
                .await
                .map_err(|error| error.to_string()),
            None => services::set_desired_state(
                database,
                &held.service.id,
                crate::domain::entities::service::DesiredState::Stopped,
            )
            .await
            .map_err(|error| error.to_string()),
        };
    }

    // Garage refuses to delete a bucket that holds an object, so one its
    // owner deleted on a report that said it was empty, and that took an
    // upload since, stays here holding it — named, rather than lost.
    let mut kept = Vec::new();
    if let (false, Ok(admin)) = (
        gone.is_empty(),
        crate::infra::garage::admin_for(database, &held.service.id).await,
    ) {
        for name in &gone {
            if let Err(reason) = admin.delete_bucket(name).await {
                kept.push(format!("{name} ({reason})"));
            }
        }
    }
    let kept = match kept.is_empty() {
        true => Ok(()),
        false => Err(format!(
            "the store kept buckets its owner deleted, because Garage would not delete them: {}",
            kept.join(", ")
        )),
    };

    let started = match &deployer {
        Some(deployer) => deployer.started_from(&held.project, &held.service).await,
        None => None,
    };
    let replace = replaces(started, changed);
    let running = crate::infra::garage::running_here(database, &held.service.id)
        .await
        .is_some();
    if replace || !running {
        let command = crate::infra::deploy::jobs::DeployService::new(&held.service.id, None);
        wabot::async_jobs::run_command(container, &command)
            .await
            .map_err(|error| format!("could not queue the deployment: {error}"))?;
        tracing::info!(service = %held.service.slug, "an errand asked this node to keep a store");
        return kept;
    }
    crate::infra::garage::converge_if_running(database, &held.service.id)
        .await
        .map_err(|reason| format!("the store did not take its buckets and keys: {reason}"))?;
    kept
}

/// Whether a store's container is replaced for an instruction, or its
/// buckets and keys put into the one running.
///
/// A container says what it was started from, and one that does not was
/// started before they did: for that one, `changed` — what the rows said
/// before this instruction — decides, as it always did.
fn replaces(started: Option<crate::infra::deploy::instruction::Started>, changed: bool) -> bool {
    use crate::infra::deploy::instruction::Started;
    match started {
        Some(Started::AsSaid) => false,
        Some(Started::Otherwise) => true,
        Some(Started::Unlabelled) | None => changed,
    }
}

/// Put an errand's refusal on the copies it was about, which is what the
/// report carries home. An errand's own outcome reaches only the owner's
/// journal, and a store that never started with the reason only there is a
/// store that never started for no reason anybody can see.
async fn note_on_copies(
    database: &SqliteDatabase,
    authority: &str,
    project: &str,
    service: &str,
    reason: &str,
) {
    let Ok(projects) = crate::infra::repositories::projects::all(database).await else {
        return;
    };
    let Some(project) = projects
        .into_iter()
        .find(|held| held.name == project && held.origin_node_id.as_deref() == Some(authority))
    else {
        return;
    };
    let slug = crate::domain::values::slug::Slug::of(service);
    let Ok(Some(service)) = services::in_project(database, &project.id, slug.as_str()).await else {
        return;
    };
    for replica in replicas::of_service(database, &service.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|replica| replica.is_here())
    {
        let _ = replicas::set_last_error(database, &replica.id, Some(reason)).await;
    }
}

/// The rows a store errand describes, with ids of this node's own.
fn store_contents(
    service_id: &str,
    told: &errand::Store,
) -> (
    Vec<crate::domain::entities::bucket::Bucket>,
    Vec<(String, crate::domain::entities::bucket_key::BucketKey)>,
) {
    use crate::domain::values::cors_origin::CorsOrigin;
    let buckets = told
        .buckets
        .iter()
        .map(|bucket| crate::domain::entities::bucket::Bucket {
            id: format!("bkt-{}", wabot::prelude::password::generate(12)),
            service_id: service_id.to_string(),
            name: crate::domain::values::bucket_name::BucketName::stored(&bucket.name),
            max_size: bucket.max_size,
            public: bucket.public || bucket.public_hostname.is_some(),
            public_hostname: bucket.public_hostname.clone(),
            cors_origins: bucket
                .cors_origins
                .iter()
                .filter_map(|origin| CorsOrigin::parse(origin).ok())
                .collect(),
            expire_days: bucket.expire_days,
            abort_uploads_days: bucket.abort_uploads_days,
        })
        .collect();
    let keys = told
        .keys
        .iter()
        .map(|key| {
            (
                key.bucket.clone(),
                crate::domain::entities::bucket_key::BucketKey {
                    id: format!("bk-{}", wabot::prelude::password::generate(12)),
                    bucket_id: String::new(),
                    name: key.name.clone(),
                    access_key_id: key.access_key_id.clone(),
                    secret_key: key.secret_key.clone(),
                    access: crate::domain::entities::bucket_key::Access::parse(&key.access),
                },
            )
        })
        .collect();
    (buckets, keys)
}

async fn converge(
    database: &SqliteDatabase,
    container: &Container,
    held: &Held,
    image: &str,
    running: bool,
) -> Result<(), String> {
    // Stopped, and still placed here. Distinct from the branch above in
    // the way that matters: the rows stay, so the copies come back where
    // they were when the owner starts the service again, with their
    // volumes and their slots. Written as this node's own intent — a
    // `desired_state` the local reconciliation reads — because otherwise
    // the next boot here would start back what the other node just said
    // to stop.
    if !running {
        return match container.try_resolve::<crate::infra::deploy::Deployer>() {
            Ok(deployer) => deployer
                .stop(&held.project, &held.service)
                .await
                .map_err(|error| error.to_string()),
            // No deployer is no containerd: the intent is still worth
            // recording, and the next start here will read it.
            Err(_) => services::set_desired_state(
                database,
                &held.service.id,
                crate::domain::entities::service::DesiredState::Stopped,
            )
            .await
            .map_err(|error| error.to_string()),
        };
    }
    // Its own job, on its own queue. This is the whole of "deploying is
    // local": the authority asked, and what runs is this node's own
    // deployment, indistinguishable from one somebody clicked here.
    let command = crate::infra::deploy::jobs::DeployService::new(&held.service.id, None);
    wabot::async_jobs::run_command(container, &command)
        .await
        .map_err(|error| format!("could not queue the deployment: {error}"))?;

    tracing::info!(service = %held.service.id, %image, "an errand queued a deployment");
    Ok(())
}

/// Make the volume rows of a hosted service exactly the ones its owner
/// declared.
///
/// A row the owner dropped goes and its directory stays, as it does on the
/// owner: what the next deployment mounts is one decision, throwing away
/// what a copy wrote is another, and nobody made the second one here.
/// Dropped before any is added, so a name that moved to another path is
/// not refused as a duplicate of itself.
async fn keep_volumes(
    database: &SqliteDatabase,
    service_id: &str,
    wanted: &[errand::KeptVolume],
) -> Result<(), String> {
    let held = crate::infra::repositories::volumes::of_service(database, service_id)
        .await
        .map_err(|error| error.to_string())?;
    let same = |volume: &crate::domain::entities::volume::Volume, kept: &errand::KeptVolume| {
        volume.name == kept.name && volume.path == kept.path
    };
    for volume in held
        .iter()
        .filter(|volume| !wanted.iter().any(|kept| same(volume, kept)))
    {
        crate::infra::repositories::volumes::delete(database, &volume.id)
            .await
            .map_err(|error| error.to_string())?;
    }
    for kept in wanted
        .iter()
        .filter(|kept| !held.iter().any(|volume| same(volume, kept)))
    {
        crate::infra::repositories::volumes::create(database, service_id, &kept.name, &kept.path)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::deploy::instruction::Started;

    /// Restarting a store to add a bucket would cut every upload in
    /// flight, and Deploy pressed on its owner has to reach it all the
    /// same: the rows before an instruction cannot tell the two apart, and
    /// what the container was started from can.
    #[test]
    fn a_store_is_replaced_for_what_starts_a_container_and_not_for_a_bucket() {
        assert!(!replaces(Some(Started::AsSaid), true));
        assert!(replaces(Some(Started::Otherwise), false));
        assert!(replaces(Some(Started::Unlabelled), true));
        assert!(!replaces(Some(Started::Unlabelled), false));
        assert!(replaces(None, true));
        assert!(!replaces(None, false));
    }
}
