//! What a node does with another node's instruction for a plain service.
//!
//! Two halves, because the owner runs only the second. *Record* writes
//! what the instruction leaves here: the rows this node's pages and
//! reports read. *Converge* makes the machine match. On the owner the rows
//! are where the instruction came from, and recording it there would point
//! the service at a digest instead of the tag it watches, copy every
//! group's variables into it, and delete it when all its copies run
//! elsewhere. So `record` is reached only from the collector, with the node
//! that sent the instruction.

use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::infra::config::Config;
use crate::infra::network::collect;
use crate::infra::network::errand;
use crate::infra::repositories::ports;
use crate::infra::repositories::registry_credentials;
use crate::infra::repositories::replicas;
use crate::infra::repositories::services;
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
pub struct Arrived {
    host: errand::Host,
    whole: serde_json::Value,
}

impl Arrived {
    pub fn read(payload: serde_json::Value) -> Result<Self, String> {
        let host = serde_json::from_value(payload.clone())
            .map_err(|error| format!("that is not a host errand: {error}"))?;
        Ok(Self {
            host,
            whole: payload,
        })
    }
}

#[cfg(test)]
impl From<errand::Host> for Arrived {
    fn from(host: errand::Host) -> Self {
        Self {
            whole: serde_json::to_value(&host).expect("plain data"),
            host,
        }
    }
}

pub async fn hold(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    from: &str,
    arrived: Arrived,
) -> Result<(), String> {
    let (running, image) = (arrived.host.running, arrived.host.image.clone());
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
    arrived: Arrived,
) -> Result<Option<Held>, String> {
    let Arrived { host, mut whole } = arrived;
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

    // Without the credential it travelled with: that is kept once, where
    // a pull reads it.
    if let Some(fields) = whole.as_object_mut() {
        fields.remove("username");
        fields.remove("secret");
    }
    services::set_held(database, &service.id, &whole.to_string())
        .await
        .map_err(|error| error.to_string())?;

    Ok(Some(Held { project, service }))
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
