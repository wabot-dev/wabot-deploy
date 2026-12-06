//! Asking every authority what it wants done, and doing it.
//!
//! The far half of [`super::errand`]. This node dials out — over the
//! certificate it enrolled through — because nothing can dial *in* to a
//! private node, which is the reason private nodes exist.
//!
//! ## Obeying is local
//!
//! A `host` errand does not carry a job. It carries a description, and
//! this node writes its own project, its own service row and its own
//! deploy job from it. `deploy` still talks to this node's containerd.
//! Nothing about the queue is distributed.
//!
//! ## Every step is convergent
//!
//! An errand is handed over again whenever the answer did not get back,
//! so carrying one out twice has to mean the same as once: the project
//! is created only if absent, the service is updated rather than
//! duplicated, and the deploy is the same deploy the console queues.

use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use super::errand::{self, Errand, Kind};
use crate::domain::values::destinations::Destinations;
use crate::infra::config::Config;
use crate::infra::repositories::databases;
use crate::infra::repositories::egress;
use crate::infra::repositories::ports;
use crate::infra::repositories::registry_credentials;
use crate::infra::repositories::replicas;
use crate::infra::repositories::services;
use crate::infra::runtime::images::Credential;

/// How often a node asks. Short enough that a deployment somebody
/// queued does not feel queued for ever, long enough that a hundred
/// nodes are not a hundred requests a second — and it is a floor on
/// latency rather than a cost, because an authority with nothing to say
/// answers an empty list.
const EVERY: std::time::Duration = std::time::Duration::from_secs(15);

/// The doorbell: how an authority says "come and ask me".
///
/// ## Why this can exist at all
///
/// Because the premise it was ruled out by is false. See
/// `docs/network.md` phase 9: a private node behind NAT answers on its
/// overlay address, verified, in about a tenth of a second — which is
/// what the edge has been doing since phase 7. The authority rings, and
/// the node collects the way it always has.
///
/// ## Why it carries nothing
///
/// The errand still travels the other way, over the control plane, with
/// the credential. This says only "there is something" — so the worst a
/// stranger who reached it could do is ask this node to do what it was
/// going to do within fifteen seconds anyway, and [`WAKE_FLOOR`] bounds
/// even that.
///
/// The plan promised a source guard as well — only from inside the
/// overlay — and a handler here cannot see its caller's address: the
/// framework builds the server without `ConnectInfo`, so that guard is a
/// change to `wabot-rust` rather than to this file. The honest tightening
/// is a token the node mints at join and the authority presents; until
/// then this is unauthenticated on purpose and says so.
#[derive(Default)]
pub struct Doorbell {
    notify: tokio::sync::Notify,
}

impl Doorbell {
    /// Ask the loop to collect now. Never blocks.
    pub fn ring(&self) {
        self.notify.notify_one();
    }

    async fn rung(&self) {
        self.notify.notified().await;
    }
}

/// The most often a ring can shorten the wait.
///
/// A doorbell nobody can authenticate is an amplifier without one: an
/// inbound request that costs this node a round trip to each authority.
/// This is the floor, so however often it is rung the traffic stays in
/// the same order as the loop's own.
const WAKE_FLOOR: std::time::Duration = std::time::Duration::from_secs(2);

/// The loop, for the runner to hold beside the others.
///
/// A service that returns ends the process, so this waits on the cancel
/// token rather than falling out of the loop — the same shape as the
/// certificate loop next to it.
/// The CPU reading the last report was worked out against.
///
/// A rate is the difference between two samples, and the node holding a
/// copy is the only one that has both — so it divides here and what
/// crosses is millicores rather than a counter. The owner receiving a
/// counter would have to divide by the gap since the last report, which is
/// fifteen seconds when everything is well and unknown when it is not.
///
/// Held for the process rather than passed through: `report_now` is called
/// from a finished deployment as well as from the loop, and both want to
/// measure against whatever was read last rather than each keeping their
/// own history.
static LAST_CPU: std::sync::Mutex<Option<crate::infra::node::cpu::Sample>> =
    std::sync::Mutex::new(None);

pub async fn loop_forever(
    database: std::sync::Arc<SqliteDatabase>,
    config: Config,
    container: Container,
    doorbell: std::sync::Arc<Doorbell>,
    cancel: wabot::lifecycle::Cancel,
) -> anyhow::Result<()> {
    let mut last = None;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => return Ok(()),
            _ = tokio::time::sleep(EVERY) => {}
            // Somebody queued something and said so. The whole of what
            // this buys is the fifteen seconds an instruction used to
            // spend waiting to be noticed, which is what made the
            // console's play control feel broken while the work itself
            // took no time at all.
            _ = doorbell.rung() => {
                if last.is_some_and(|at: tokio::time::Instant| at.elapsed() < WAKE_FLOOR) {
                    continue;
                }
                last = Some(tokio::time::Instant::now());
                tracing::debug!("woken: collecting now");
            }
        }
        let settled = run_once(&database, &config, &container).await;
        if settled > 0 {
            tracing::info!(settled, "errands carried out");
        }
    }
}

/// Ask every authority once, and carry out what comes back.
///
/// Returns how many errands were settled. Never fails as a whole: one
/// authority that cannot be reached must not stop the others, and one
/// errand that fails is *reported* rather than thrown — the failure
/// belongs on the authority's record of it.
pub async fn run_once(database: &SqliteDatabase, config: &Config, container: &Container) -> usize {
    let authorities = match super::authorities(database).await {
        Ok(authorities) => authorities,
        Err(error) => {
            tracing::warn!(%error, "could not read this node's authorities");
            return 0;
        }
    };

    let mut settled = 0;
    for authority in authorities.iter().filter(|a| a.live()) {
        settled += from_one(database, config, container, &authority.node_id).await;
    }
    settled += from_here(database, config, container).await;
    settled
}

/// Hand an authority the errands this node queued for it.
///
/// **Nothing did this.** Collection asks a node's authorities, so an
/// errand addressed to an authority was asked for by nobody: it sat
/// pending for ever and the thing it asked for never happened. Not a
/// rare corner either — being an edge is a row like any other, so a
/// service owned by a joined node and served by the node that enrolled
/// it produces one every time somebody ticks the box. There is one on
/// the Alpine test node, five days old, for a name the Ubuntu node was
/// never told to answer for.
///
/// Settled here on the strength of the answer, which says the far node
/// has it — not that it is done. What obeying it does happens on that
/// node's own pass, and how it went is that node's business: this is
/// the one direction where the asker cannot be told, because the asker
/// is the one that dials.
async fn hand_over(
    database: &SqliteDatabase,
    node_id: &str,
    endpoint: &str,
    secret: &str,
    trust: super::call::Trust<'_>,
) {
    let waiting = match errand::waiting(database, node_id).await {
        Ok(waiting) => waiting,
        Err(error) => {
            tracing::warn!(%error, authority = %node_id, "could not read what to hand over");
            return;
        }
    };

    for order in waiting {
        match super::call::ask(endpoint, secret, order.kind.as_str(), &order.payload, trust).await {
            Ok(()) => match errand::settle(database, node_id, &order.id, None).await {
                Ok(_) => tracing::info!(
                    errand = %order.id, authority = %node_id,
                    "handed an errand to this node's authority"
                ),
                Err(error) => tracing::warn!(%error, errand = %order.id,
                        "could not settle a handed-over errand"),
            },
            // Left pending, deliberately: the next pass tries again.
            // An authority that cannot be reached is the ordinary state
            // of a machine somewhere else, and a failure recorded here
            // would be one nobody ever retries.
            Err(error) => tracing::debug!(
                %error, errand = %order.id, authority = %node_id,
                "could not hand an errand to this node's authority"
            ),
        }
    }
}

/// The errands this node queued for itself.
///
/// **Nothing collected these.** Collection asks a node's *authorities*,
/// and a node that takes instructions from nobody has none — so an
/// errand addressed to this machine sat pending for ever, and the thing
/// it asked for never happened. Being an edge is a row like any other,
/// including for the node that owns the service, so the console writes
/// one of these every time somebody ticks this node's own box: there is
/// one on the Ubuntu test node, an empty-upstream withdrawal, waiting
/// since today.
///
/// Carried out here, in the same pass and by the same `carry_out`, and
/// settled in the local table rather than over the network — which is
/// the whole difference: there is no call to make and no failure to
/// tolerate. Nothing about the instruction changes because both ends
/// are this machine.
async fn from_here(database: &SqliteDatabase, config: &Config, container: &Container) -> usize {
    let me = match super::me(database).await {
        Ok(Some(me)) => me.id,
        // A node that has never been on a network has no id of its own
        // and cannot have addressed itself.
        Ok(None) => return 0,
        Err(error) => {
            tracing::warn!(%error, "could not read this node's own row");
            return 0;
        }
    };

    let waiting = match errand::waiting_here(database, &me).await {
        Ok(waiting) => waiting,
        Err(error) => {
            tracing::warn!(%error, "could not read this node's own errands");
            return 0;
        }
    };

    let mut settled = 0;
    for (order, from) in waiting {
        let id = order.id.clone();
        // Who asked, which is not always this node any more: one handed
        // over by a node this one enrolled is obeyed *for them*, so the
        // consent check and the origin recorded on the rows are about
        // them. `None` is this node's own, and needs no permission from
        // itself.
        let asked_by = from.unwrap_or_else(|| me.clone());
        let outcome = carry_out(database, config, container, &asked_by, order).await;
        if let Err(reason) = &outcome {
            tracing::warn!(errand = %id, %reason, "could not carry out this node's own errand");
        }
        match errand::settle(database, &me, &id, outcome.err().as_deref()).await {
            Ok(true) => settled += 1,
            // Already settled, which a pass that overlapped with
            // another would find and is not news.
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, errand = %id, "could not settle an own errand"),
        }
    }
    settled
}

async fn from_one(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    node_id: &str,
) -> usize {
    let Some(secret) = super::credential_for(database, node_id).await else {
        // A node that joined before errands existed. Re-joining is what
        // fixes it, and saying so once a minute would be noise — the
        // console and `doctor` are where it belongs.
        tracing::debug!(authority = %node_id, "no credential for this authority");
        return 0;
    };
    let (endpoint, anchor) = match super::find(database, node_id).await {
        Ok(Some(node)) => (node.endpoint, node.ca_pem),
        Ok(None) => (None, None),
        Err(error) => {
            tracing::warn!(%error, "could not read an authority's row");
            return 0;
        }
    };
    let Some(endpoint) = endpoint else {
        return 0;
    };
    let trust = super::call::Trust {
        pinned: None,
        anchor: anchor.as_deref(),
    };

    // What this node's copies of that node's services are doing, before
    // asking for more work — so an authority queueing something has just
    // heard the truth about what is already there, and a replica evicted
    // here stops being asked for in the same round trip.
    report_to(
        database, config, container, node_id, &endpoint, &secret, trust,
    )
    .await;

    // Who else is on that network, before anything is carried out.
    //
    // **After the report** so the answer reflects the endpoint this node
    // has just sent, and **before the errands** so an errand naming a
    // sibling's overlay address is obeyed with a session already in place.
    // A failure costs nothing: the pass goes on, and the census is asked
    // for again in fifteen seconds.
    learn_the_network(
        database, config, container, node_id, &endpoint, &secret, trust,
    )
    .await;

    // And what this node has asked *that* one to do. Before collecting
    // for the same reason the report is: what comes back should be
    // computed after this node has said everything it has to say.
    hand_over(database, node_id, &endpoint, &secret, trust).await;

    let waiting = match super::call::errands(&endpoint, &secret, trust).await {
        Ok(waiting) => {
            // The machine is up, whatever the tunnel to it is doing — which
            // is what tells a stuck path from a node that is switched off.
            super::repair::answered(node_id);
            waiting
        }
        Err(error) => {
            // Expected often enough not to be a warning: an authority
            // is a machine somewhere else, and this runs on a timer.
            tracing::debug!(%error, authority = %node_id, "could not ask for errands");
            return 0;
        }
    };

    let mut settled = 0;
    for order in waiting {
        let id = order.id.clone();
        let outcome = carry_out(database, config, container, node_id, order).await;
        if let Err(reason) = &outcome {
            tracing::warn!(errand = %id, %reason, "could not carry out an errand");
        }

        // Reported even when it failed. An errand nobody answered stays
        // pending for ever on the other node, which is the one state
        // this must not produce.
        match super::call::settle(&endpoint, &secret, &id, outcome.err(), trust).await {
            Ok(()) => settled += 1,
            Err(error) => tracing::warn!(%error, errand = %id, "could not report an errand"),
        }
    }

    // And say what a *stop* did, now rather than in fifteen seconds: that
    // one happens inside `carry_out`, so by here it has happened.
    //
    // A deployment has not. It is queued as this node's own job — which
    // is the whole of "obeying is local" — and it reports itself when it
    // finishes, from `deploy::jobs`. Reporting a deployment here would
    // send the state from before it ran and call it news.
    if settled > 0 {
        report_to(
            database, config, container, node_id, &endpoint, &secret, trust,
        )
        .await;
    }
    settled
}

/// Learn the other members of an authority's network.
///
/// The overlay follows the rows — `tunnel::peers` builds a peer for every
/// one that has a key and an address — so this is the whole of the mesh:
/// what was a star is a star of *knowledge*, and a census ends it.
///
/// `tunnel::ensure` only when something moved. Calling it every pass would
/// be a netlink read every fifteen seconds and, on a node whose kernel
/// refuses the interface, a warning line at the same rate.
async fn learn_the_network(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    node_id: &str,
    endpoint: &str,
    secret: &str,
    trust: super::call::Trust<'_>,
) {
    let roster = match super::call::roster(endpoint, secret, trust).await {
        Ok(roster) => roster,
        Err(error) => {
            // Expected often enough not to be a warning, like the errand
            // fetch beside it: an authority is a machine somewhere else
            // and this runs on a timer. An authority too old to have the
            // endpoint answers 404 here, and the node goes on exactly as
            // it did before there was one.
            tracing::debug!(%error, authority = %node_id, "could not ask who else is here");
            return;
        }
    };

    let applied = match super::roster::apply(database, &roster).await {
        Ok(applied) => applied,
        Err(error) => {
            tracing::warn!(%error, authority = %node_id, "could not record the network");
            return;
        }
    };

    // A conflict is stored rather than logged: two nodes claiming one
    // overlay address is a peer that can never work, and a warning in a
    // journal is not where somebody will find out why.
    if let Err(error) = super::roster::record_conflicts(database, &applied.conflicts).await {
        tracing::warn!(%error, "could not record an address two nodes claim");
    }

    if applied.changed > 0 {
        tracing::info!(
            authority = %node_id,
            learned = applied.changed,
            "the network's other members"
        );
        if let Err(error) = super::tunnel::ensure(database, config).await {
            tracing::warn!(%error, "could not put the new members on the overlay");
        }
    }
    if applied.renamed > 0 {
        crate::infra::dns::names::changed(container, database).await;
    }
}

/// Tell every authority what this node is holding, right now.
///
/// The loop says it every fifteen seconds, which is the wrong latency for
/// something somebody is watching: a copy that started a second ago reads
/// as "waiting for that node" on the console that asked for it, and a
/// quarter of a minute of that is indistinguishable from nothing having
/// happened. So whatever changes what this node holds says so when it
/// changes it — see `deploy::jobs`.
///
/// Quiet on failure by design: this is an extra, and the loop is what
/// guarantees the state gets there eventually.
pub async fn report_now(database: &SqliteDatabase, config: &Config, container: &Container) {
    let authorities = match super::authorities(database).await {
        Ok(authorities) => authorities,
        Err(error) => {
            tracing::debug!(%error, "could not read this node's authorities");
            return;
        }
    };

    for authority in authorities.iter().filter(|a| a.live()) {
        let Some(secret) = super::credential_for(database, &authority.node_id).await else {
            continue;
        };
        let Ok(Some(node)) = super::find(database, &authority.node_id).await else {
            continue;
        };
        let Some(endpoint) = node.endpoint.as_deref() else {
            continue;
        };
        report_to(
            database,
            config,
            container,
            &authority.node_id,
            endpoint,
            &secret,
            super::call::Trust {
                pinned: None,
                anchor: node.ca_pem.as_deref(),
            },
        )
        .await;
    }
}

/// One report, to one authority.
///
/// Always sent, even holding nothing. This used to be skipped when it
/// carried no replicas, which stopped being true the moment the report
/// started carrying where the world can dial this node: a node holding
/// nothing is exactly the one that has never been given work, so it
/// stayed private on its authority for ever and could never be chosen as
/// an edge — which is the whole of what that field was added for.
async fn report_to(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    node_id: &str,
    endpoint: &str,
    secret: &str,
    trust: super::call::Trust<'_>,
) {
    match report_for(database, config, container, node_id).await {
        Ok(report) => match super::call::report(endpoint, secret, &report, trust).await {
            Ok(heard) => hear(database, node_id, &heard).await,
            Err(error) => tracing::debug!(%error, authority = %node_id, "could not report"),
        },
        Err(error) => tracing::warn!(%error, "could not read what this node is holding"),
    }
}

/// What an authority said back to a report.
async fn hear(database: &SqliteDatabase, authority: &str, heard: &super::api::Heard) {
    let Some(allows) = &heard.allows else {
        return;
    };
    let allows = crate::domain::values::capability::parse_list(allows);
    match super::accept_allows(database, authority, &allows).await {
        Ok(true) => tracing::info!(
            %authority,
            allows = %crate::domain::values::capability::to_list(&allows),
            "learned what an authority lets this node ask of it"
        ),
        Ok(false) => {}
        Err(error) => {
            tracing::warn!(%error, %authority, "could not record what an authority allows")
        }
    }
}

/// What this node is running on behalf of `authority`.
///
/// Read from the rows rather than from containerd: the deploy path
/// already writes what happened to each replica, and asking the runtime
/// again here would be a second opinion that can disagree with the one
/// the console shows.
async fn report_for(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
) -> Result<super::api::Report, String> {
    let projects = crate::infra::repositories::projects::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let mut replicas = Vec::new();

    // What each container here is using, read once for the whole report.
    // The node that placed these copies cannot read this machine's
    // cgroups, so if the figure does not travel it does not exist there.
    //
    // No deployer is no containerd, which is every test in this file and a
    // node whose runtime will not answer. The report is still worth
    // sending: the rest of it is rows.
    let deployer = container
        .try_resolve::<crate::infra::deploy::Deployer>()
        .ok();
    let used = match &deployer {
        Some(deployer) => deployer.memory().await.containers,
        None => Default::default(),
    };

    // And the rate, against whatever was read for the last report. The
    // first one after a start has nothing to subtract from and carries no
    // CPU at all — the owner leaves the column as it was rather than
    // writing a nought somebody would believe.
    let busy = match &deployer {
        Some(deployer) => {
            let now = crate::infra::node::cpu::sample(&deployer.cgroups().await);
            let mut last = LAST_CPU
                .lock()
                .expect("the CPU sample is not held across a panic");
            let busy = last
                .as_ref()
                .and_then(|before| crate::infra::node::cpu::between(before, &now));
            *last = Some(now);
            busy
        }
        None => None,
    };

    for project in projects
        .iter()
        .filter(|project| project.origin_node_id.as_deref() == Some(authority))
    {
        for service in services::all(database, Some(&project.id))
            .await
            .map_err(|error| error.to_string())?
        {
            for replica in replicas::of_service(database, &service.id)
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .filter(|replica| replica.is_here())
            {
                replicas.push(super::api::ReplicaState {
                    project: project.name.clone(),
                    service: service.name.clone(),
                    slot: replica.slot,
                    address: replica.address.clone(),
                    overlay_port: replica.overlay_port,
                    overlay_ports: replica.overlay_ports.clone(),
                    error: replica.last_error.clone(),
                    evicted: replica.evicted(),
                    memory: used
                        .get(&replica.container_id(&project.slug, &service.slug))
                        .copied(),
                    // Walked here rather than sent as a total, because the
                    // volume is this machine's directory and its size is
                    // not something the node that placed the copy could
                    // ever compute.
                    disk: crate::infra::repositories::volumes::used_by(
                        &config.node.data_dir,
                        &replica.container_id(&project.slug, &service.slug),
                    ),
                    // Already divided. See `LAST_CPU`: a counter crossing
                    // the network would be arithmetic on a guess at the
                    // far end.
                    cpu: busy.as_ref().and_then(|busy| {
                        busy.containers
                            .get(&replica.container_id(&project.slug, &service.slug))
                            .copied()
                    }),
                    buckets: match service.kind.is_store() && !replica.evicted() {
                        true => {
                            crate::infra::garage::measure(
                                database,
                                &service.id,
                                std::time::Duration::from_secs(3),
                            )
                            .await
                        }
                        false => None,
                    },
                });
            }
        }
    }

    // This node's own reachability, as it sees it. The authority cannot
    // work it out: everything it knows about this node arrived through
    // a token or over the overlay.
    //
    // **An empty string, never an absent field.** `note_reachability`
    // reads absent as "an older node cannot say" and keeps what it has,
    // and empty as "I have none" — a distinction that has to exist,
    // because a report that omits a field must not undo what arrived at
    // join. Nothing ever sent the empty one, so a node that *stopped*
    // being public never told anybody: measured on the test pair, where
    // the public node still held the private one as
    // `192.168.1.55:443` — the address that node was named after before
    // the console answered on its own — and therefore as **public**. It
    // pointed its tunnel at an address on somebody else's network at
    // every start, and `may_be_edge` would have offered it for a
    // hostname it can never answer for.
    let endpoint = Some(
        super::me(database)
            .await
            .map_err(|error| error.to_string())?
            .and_then(|me| me.endpoint)
            .unwrap_or_default(),
    );

    // And what this node has agreed that authority may ask of it. It
    // travels on every report rather than only at join time, for the
    // same reason the endpoint does: a node that revoked something an
    // hour ago should stop being offered for it, and the alternative is
    // the other end finding out from an errand it refuses.
    let allows = crate::domain::values::capability::to_list(
        &super::capability::granted_to(database, authority).await,
    );

    Ok(super::api::Report {
        replicas,
        endpoint,
        allows: Some(allows),
        // And this node's own authority, so the node reading this can dial
        // back over the overlay. On every report for the reason `allows`
        // is: a node enrolled before phase 9 becomes reachable on its next
        // poll rather than needing to join again.
        ca: crate::infra::edge::certs::ca_certificate_pem(database)
            .await
            .ok(),
        // How full this machine is. Read here rather than stored: it is
        // this node's own answer about itself, and the only place that can
        // be asked. The authority's page for this node showed nothing at
        // all before — it has no meters for a machine it cannot reach.
        usage: Some(usage(config)),
        // And what it has left to promise, which the meter beside it
        // cannot answer: a machine with little in use may have undertaken
        // all of it. This is what a node placing a copy needs, and it
        // could not be worked out from anywhere but here.
        capacity: capacity(database, container).await,
        // The addresses this machine holds, read live like the usage
        // beside it. It is what lets a private sibling on the same LAN
        // dial this one at all — on the internet neither has an endpoint,
        // and that has no answer.
        lan: Some(crate::infra::network::lan::addresses()),
        // And where its WireGuard listens, which is part of that address
        // now that a node behind NAT can move.
        port: Some(super::port::own(database, config).await),
        // What this node is running, so a console elsewhere can say which
        // machine is behind — and so an instruction to catch up has
        // something to be compared against.
        version: Some(crate::infra::update::VERSION.to_string()),
        // And how the last update went, which is the one thing the errand
        // path cannot carry: it was settled before the install began.
        // Empty is "nothing wrong", which clears whatever was there.
        update_note: Some(update_note(database).await),
        // And what that node may present when it dials this one back.
        // Recomputed per authority rather than kept: see
        // `network::dial_secret_for`.
        dial: super::dial_secret_for(database, authority)
            .await
            .map_err(|error| error.to_string())
            .ok(),
        name_servers: Some(crate::infra::dns::names::of_this_node(database).await),
    })
}

/// The last update's failure, in one line, or nothing.
///
/// Read from the run row on the machine that ran it — the only place it
/// exists. A run that is still going is not a failure and says nothing:
/// the version arriving is how success is seen, and a line about an
/// update in flight would be stale before it landed.
async fn update_note(database: &SqliteDatabase) -> String {
    match crate::infra::update::runs::latest(database).await {
        Ok(Some(run)) if run.status == crate::infra::update::runs::Status::Failed => {
            let reason = run
                .detail
                .unwrap_or_else(|| "no reason recorded".to_string());
            format!("{} failed: {reason}", run.to_version)
        }
        Ok(_) => String::new(),
        Err(error) => {
            tracing::warn!(%error, "could not read the last update");
            String::new()
        }
    }
}

/// This machine's own totals, for the report.
///
/// Totals and not the breakdown: which process holds which megabyte is
/// this machine's internals, its own console shows them, and no decision
/// on another node turns on them. What the other end needs is whether
/// this one is running out.
fn usage(config: &Config) -> super::Usage {
    // No container pids, and it costs nothing: `used()` is
    // `total - available`, both straight from the kernel, and the map only
    // decides how the *parts* are attributed. The parts do not travel, so
    // asking containerd for a pid per replica would be a round trip for a
    // number this report does not carry.
    let snapshot = crate::infra::node::memory::read(&std::collections::BTreeMap::new());
    let disk = crate::infra::node::disk::breakdown(
        &config.node.data_dir,
        std::path::Path::new(crate::infra::node::disk::CONTAINERD_ROOT),
    );
    super::Usage {
        memory_total: snapshot.total,
        memory_used: snapshot.used(),
        disk_total: disk.filesystem.total,
        disk_free: disk.filesystem.available,
    }
}

/// What this node has left to promise, for the report.
///
/// The sibling of [`usage`] and a different question: used memory is
/// what containers are touching right now, and this is what the node
/// will *accept*. A machine with 200 MB in use may have undertaken every
/// byte it has to services that happen to be idle, so a placement that
/// read the meter would place onto a full machine.
///
/// **Allocatable is computed here, not there.** The reserve is this
/// operator's setting, so what travels is the answer rather than the
/// ingredients — a reader recomputing `total - default` would contradict
/// the operator of a machine it does not administer.
///
/// `None` when there is no deployer, which is a node without containerd:
/// it cannot say what it has promised, and saying zero would read as a
/// machine with everything free. What cannot be measured is not
/// enforced, and is not chosen either.
async fn capacity(database: &SqliteDatabase, container: &Container) -> Option<super::Capacity> {
    let deployer = container
        .try_resolve::<crate::infra::deploy::Deployer>()
        .ok()?;
    let committed = deployer.committed().await;
    let memory_reserve = crate::infra::node::settings::memory_reserve(database).await;
    let cpu_reserve = crate::infra::node::settings::cpu_reserve(database).await;
    let total = deployer.memory().await.total;
    Some(super::Capacity {
        memory_allocatable: crate::domain::policies::presets::allocatable_memory(
            total,
            memory_reserve,
        ),
        memory_committed: committed.memory,
        cpu_allocatable: crate::infra::node::cpu::allocatable_millicores(cpu_reserve),
        cpu_committed: committed.cpu,
        unbounded: u32::try_from(committed.unbounded).unwrap_or(u32::MAX),
    })
}

/// Do what one errand says, or say why not.
async fn carry_out(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    order: Errand,
) -> Result<(), String> {
    // The same map the door uses, so the two cannot disagree — an errand
    // accepted and then refused is the state this came out of. `carry_out`
    // still asks: an errand can be queued locally, arrive before a grant
    // was withdrawn, or be handed over by a node running an older version
    // whose door did not check.
    if let Some(needed) = errand::consent_for(order.kind, &order.payload) {
        allowed(database, authority, needed).await?;
    }

    // Taken before the payload is moved out of `order`. A `command`
    // errand is identified by it — see `do_once`, where the id is the
    // whole of what stops an imperative happening twice.
    let id = order.id.clone();

    match order.kind {
        Kind::Host => {
            let host: errand::Host = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a host errand: {error}"))?;
            host_service(database, config, container, authority, host).await
        }
        Kind::Database => {
            // `Store`, not `Host`. Keeping somebody's data is a
            // different favour from running somebody's container, and a
            // node that agreed to the second never agreed to the first.
            allowed(
                database,
                authority,
                crate::domain::values::capability::Capability::Store,
            )
            .await?;
            let told: errand::Database = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a database errand: {error}"))?;
            hold_database(database, config, container, authority, told).await
        }
        Kind::Store => {
            let told: errand::Store = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a store errand: {error}"))?;
            let named = (told.project.clone(), told.service.clone());
            let held = hold_store(database, config, container, authority, told).await;
            if let Err(reason) = &held {
                note_on_copies(database, authority, &named.0, &named.1, reason).await;
            }
            held
        }
        Kind::Edge => {
            let edge: errand::Edge = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not an edge errand: {error}"))?;
            // **A withdrawal needs no permission.** An edge errand with
            // no upstreams asks this node to *stop* answering for a
            // name, and consent is for taking work on, not for putting
            // it down.
            //
            // Checking the grant first made revoking one self-blocking,
            // which is how this was found: the owner dropped the node,
            // correctly sent the empty errand, and the node refused the
            // one message that would have cleaned up after it. The
            // claim, the route and the certificate order all survived
            // the withdrawal of the consent they rested on — and that
            // last one repeats twice a day against an authority that
            // locks the account after five failures.
            if !edge.upstreams.is_empty() {
                allowed(
                    database,
                    authority,
                    crate::domain::values::capability::Capability::Edge,
                )
                .await?;
            }
            serve_name(database, config, container, authority, edge).await
        }
        Kind::Manage => {
            let manage: errand::Manage = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a manage errand: {error}"))?;
            be_at_release(database, container, authority, &manage.version).await
        }
        Kind::Command => {
            let command: errand::Command = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a command errand: {error}"))?;
            do_once(database, config, &id, command.action).await
        }
        Kind::Zone => {
            let zone: errand::Zone = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a zone errand: {error}"))?;
            serve_zone(database, container, authority, zone).await
        }
        Kind::Certificate => {
            let certificate: errand::Certificate = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a certificate errand: {error}"))?;
            keep_certificate(database, container, authority, certificate).await
        }
        Kind::Directory => {
            let directory: errand::Directory = serde_json::from_value(order.payload)
                .map_err(|error| format!("that is not a directory errand: {error}"))?;
            keep_directory(database, container, authority, directory).await
        }
        // An instruction from a newer node. Refused with the reason
        // rather than dropped — the authority learns that this node is
        // the old one, which is something somebody can act on.
        Kind::Unknown => {
            Err("this node is older than that instruction and does not know it".into())
        }
    }
}

/// Where a project runs, from the node it belongs to, so its containers
/// here reach what has no copy here.
///
/// Only the project's own owner may say: the directory names who may open
/// a door into the project here, and a node that could write another's
/// would name itself.
async fn keep_directory(
    database: &SqliteDatabase,
    container: &Container,
    authority: &str,
    directory: errand::Directory,
) -> Result<(), String> {
    let existing = crate::infra::repositories::projects::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|project| project.name == directory.project);
    let me = crate::infra::network::me(database)
        .await
        .ok()
        .flatten()
        .and_then(|me| me.overlay_ip);
    let an_exit = me.is_some_and(|me| directory.exits.contains(&me));
    let project = match existing {
        Some(project) => project,
        None if an_exit => {
            let granted = crate::infra::network::capability::granted_to(database, authority).await;
            if !granted.contains(&crate::domain::values::capability::Capability::Exit) {
                return Err(format!(
                    "this node does not carry {authority}'s projects to the internet"
                ));
            }
            ensure_project(database, &directory.project, authority).await?
        }
        None => return Ok(()),
    };
    if project.origin_node_id.as_deref() != Some(authority) {
        return Err(format!(
            "project {} here is not one that node placed",
            directory.project
        ));
    }
    crate::infra::repositories::directories::keep(database, &project.id, &directory)
        .await
        .map_err(|error| error.to_string())?;
    if directory.egress.is_some() || directory.members.is_empty() {
        let exits: Vec<std::net::Ipv4Addr> = directory
            .exits
            .iter()
            .filter_map(|exit| exit.parse().ok())
            .collect();
        egress::set_exits(database, &project.id, &exits)
            .await
            .map_err(|error| error.to_string())?;
    }
    let unreadable = match directory.egress.as_deref().map(Destinations::parse) {
        None => None,
        Some(Ok(destinations)) => {
            egress::set(database, &project.id, &destinations)
                .await
                .map_err(|error| error.to_string())?;
            None
        }
        Some(Err(reason)) => {
            egress::set(database, &project.id, &Destinations::default())
                .await
                .map_err(|error| error.to_string())?;
            Some(reason)
        }
    };
    if let Ok(deployer) = container.try_resolve::<crate::infra::deploy::Deployer>() {
        deployer.keep_projects_apart(false).await;
        deployer.sync_hosts().await;
    }
    match unreadable {
        Some(reason) => Err(format!(
            "where project {} may connect does not read here, so nothing of it leaves this node: {reason}",
            directory.project
        )),
        None => Ok(()),
    }
}

/// Be running this release, or say why not.
///
/// **Convergent, and that is what makes it safe.** The question asked is
/// what this node is running, never whether it has been asked before — so
/// a node already there settles the errand as satisfied at no cost, and a
/// node that was off when it was queued converges when it comes back.
///
/// It also means nothing here depends on winning a race. The install ends
/// by replacing this process, and the errand is settled by the caller
/// *after* this returns — so a restart that lands first leaves the errand
/// pending and it is collected again, at which point either the version
/// matches and it is satisfied, or it does not and trying again is right.
///
/// Everything that can be refused **now** is refused now, while there is
/// still an errand to answer with. That is where a reason reaches the node
/// that asked: an unknown tag, or a release with no build for this
/// machine, would otherwise be a version that quietly never changed. The
/// same rule the console's own install button follows, for the same
/// reason.
async fn be_at_release(
    database: &SqliteDatabase,
    container: &Container,
    authority: &str,
    tag: &str,
) -> Result<(), String> {
    if crate::infra::update::at_release(tag) {
        return Ok(());
    }
    // Refused before anything is downloaded: an update that cannot
    // restart the node ends with a new binary on disk and the old one
    // still serving.
    if !crate::infra::bootstrap::service::supervised() {
        return Err("nothing supervises this node, so it cannot restart itself".into());
    }
    if let Some(existing) = crate::infra::update::runs::in_flight(database)
        .await
        .map_err(|error| error.to_string())?
    {
        return Err(format!(
            "an update to {} is already running here",
            existing.to_version
        ));
    }

    let releases = crate::infra::update::shared()
        .releases()
        .await
        .map_err(|error| error.to_string())?;
    let release = crate::infra::update::github::find(&releases, tag)
        .ok_or_else(|| format!("no release is tagged {tag}"))?;
    if !release.installable() {
        return Err(format!(
            "{} published no build this node can install",
            release.tag
        ));
    }

    // Obeying is local — the same rule a `host` errand follows. The job
    // survives this process being replaced, which is the one thing a
    // spawned task could not do here.
    wabot::async_jobs::run_command(
        container,
        &crate::infra::update::jobs::InstallRelease {
            tag: release.tag.clone(),
            asked_by: Some(authority.to_string()),
        },
    )
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

/// Do something once, and never twice.
///
/// **This is where the ledger decides**, and it is the one place in this
/// codebase where that is right. Every other instruction is desired state
/// — "run these slots", "answer for this name", "be on this release" — and
/// asks about the thing rather than about the history. Nothing about
/// restarting is like that: asked twice it happens twice, and the process
/// it kills is the one that would have settled the errand, so being asked
/// twice is not a corner case but the ordinary path.
///
/// So the errand's **id** is the key, written before the thing is done. A
/// second collection of the same id finds it and does nothing; a node that
/// wants another restart sends another errand, which has another id.
async fn do_once(
    database: &SqliteDatabase,
    config: &Config,
    errand_id: &str,
    action: errand::Action,
) -> Result<(), String> {
    if already_obeyed(database, action, errand_id).await? {
        return Ok(());
    }

    match action {
        errand::Action::Restart => {
            if !crate::infra::bootstrap::service::supervised() {
                return Err("nothing supervises this node, so it cannot restart itself".into());
            }
            // Before the restart, because after it there is no "after".
            note_obeyed(database, action, errand_id).await?;
            tracing::info!(errand = %errand_id, "restarting, because another node asked");
            crate::infra::update::restart().map_err(|error| error.to_string())
        }
        errand::Action::BackUp => {
            // Two at once is two copies of every database on a machine
            // with one core. The refusal travels, which is the whole
            // difference from letting it queue.
            if crate::infra::backup::plan::in_progress() {
                return Err("a backup is already running here".into());
            }
            note_obeyed(database, action, errand_id).await?;
            crate::infra::backup::plan::start_in_background(
                config.clone(),
                std::sync::Arc::new(database.clone()),
            );
            Ok(())
        }
        errand::Action::Unknown => {
            Err("this node is older than that instruction and does not know it".into())
        }
    }
}

/// Whether this exact asking has been carried out already.
///
/// Named, because it is the rule and not a detail: an imperative errand
/// is identified by its **id**, so the same one collected twice does
/// nothing and a second asking is a second errand. Split out from
/// [`do_once`] so it can be tested without taking a backup or restarting
/// the process that is running the test.
async fn already_obeyed(
    database: &SqliteDatabase,
    action: errand::Action,
    errand_id: &str,
) -> Result<bool, String> {
    let obeyed = crate::infra::node::settings::read(database, &obeyed_key(action))
        .await
        .map_err(|error| error.to_string())?;
    Ok(obeyed.as_deref() == Some(errand_id))
}

async fn note_obeyed(
    database: &SqliteDatabase,
    action: errand::Action,
    errand_id: &str,
) -> Result<(), String> {
    crate::infra::node::settings::write(database, &obeyed_key(action), errand_id)
        .await
        .map_err(|error| error.to_string())
}

fn obeyed_key(action: errand::Action) -> String {
    format!("node.last_obeyed.{}", action.as_str())
}

/// Refuse an errand this node never agreed to take.
///
/// The grant is only a decision until something checks it. Without this
/// the terms screen is decoration: a node could tick nothing, and the
/// authority would keep sending errands that were carried out anyway.
///
/// Refused with the reason rather than dropped, and the reason reaches
/// the other node's errand row — so the operator who chose this sees
/// their own choice quoted back rather than a silence they have to guess
/// at. It is also how a node says "I revoked that", without needing a
/// message of its own.
pub(crate) async fn allowed(
    database: &SqliteDatabase,
    authority: &str,
    capability: crate::domain::values::capability::Capability,
) -> Result<(), String> {
    // A node needs no permission from itself. The grant table records
    // what this node agreed to do *for somebody else*, and there is no
    // row in it for the machine it lives on — so an errand this node
    // queued for itself would be refused by its own consent check,
    // which is a sentence with nobody in it.
    if super::me(database)
        .await
        .ok()
        .flatten()
        .is_some_and(|me| me.id == authority)
    {
        return Ok(());
    }

    match super::capability::granted_to(database, authority)
        .await
        .contains(&capability)
    {
        true => Ok(()),
        false => Err(format!(
            "this node has not agreed to `{}` for that node",
            capability.name()
        )),
    }
}

/// A registry that sends a credential is the authority's own, and its
/// certificate may be signed by nothing but the authority's CA — the one
/// kept at the join. Written each time, so a CA that arrived later, or one
/// that went, is what the next pull trusts.
async fn trust_the_authoritys_registry(
    database: &SqliteDatabase,
    config: &Config,
    authority: &str,
    registry: &str,
) -> Result<(), String> {
    let ca = super::find(database, authority)
        .await
        .map_err(|error| error.to_string())?
        .and_then(|node| node.ca_pem);
    crate::infra::runtime::images::trust_registry(&config.node.data_dir, registry, ca.as_deref())
        .map_err(|error| {
            format!("could not keep the certificate authority for {registry}: {error}")
        })
}

/// Run a service here, on this node's own rows.
async fn host_service(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    host: errand::Host,
) -> Result<(), String> {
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
        trust_the_authoritys_registry(database, config, authority, &host.registry).await?;
    }

    let project = ensure_project(database, &host.project, authority).await?;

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
            let held = deployer.held_here(&service.id).await;
            if let Some(refusal) =
                deployer
                    .rooms_here(held)
                    .await
                    .admits(host.memory_limit, wanted, "this node")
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
    stop_unnamed(database, config, &project, &service, &host.slots).await?;

    // Nothing left to run: the other node has taken the whole service
    // off this machine, so the rows go too. Not a tombstone — an
    // eviction leaves one because the *authority* has to be told, and
    // here the authority is the one that asked.
    if host.slots.is_empty() {
        services::delete(database, &service.id)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(());
    }

    // Stopped, and still placed here. Distinct from the branch above in
    // the way that matters: the rows stay, so the copies come back where
    // they were when the owner starts the service again, with their
    // volumes and their slots. Written as this node's own intent — a
    // `desired_state` the local reconciliation reads — because otherwise
    // the next boot here would start back what the other node just said
    // to stop.
    if !host.running {
        return match container.try_resolve::<crate::infra::deploy::Deployer>() {
            Ok(deployer) => deployer
                .stop(&project, &service)
                .await
                .map_err(|error| error.to_string()),
            // No deployer is no containerd: the intent is still worth
            // recording, and the next start here will read it.
            Err(_) => services::set_desired_state(
                database,
                &service.id,
                crate::domain::entities::service::DesiredState::Stopped,
            )
            .await
            .map_err(|error| error.to_string()),
        };
    }
    // Its own job, on its own queue. This is the whole of "deploying is
    // local": the authority asked, and what runs is this node's own
    // deployment, indistinguishable from one somebody clicked here.
    let command = crate::infra::deploy::jobs::DeployService::new(&service.id, None);
    wabot::async_jobs::run_command(container, &command)
        .await
        .map_err(|error| format!("could not queue the deployment: {error}"))?;

    tracing::info!(service = %service.id, image = %host.image, "an errand queued a deployment");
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

/// Keep a read-only copy of somebody's database here.
///
/// The same shape as `host_service` and a different set of rows: a
/// database needs its engine row, its volume and its port before the
/// deploy path will do anything but refuse. Convergent throughout, like
/// every other errand — carried out twice it means what it meant once.
///
/// **The primary's address is stored, not derived.** This node has no
/// row for the primary and never will; what it has is what it was told.
/// See migration `0031`.
async fn hold_database(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    told: errand::Database,
) -> Result<(), String> {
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
        trust_the_authoritys_registry(database, config, authority, &told.registry).await?;
    }

    let project = ensure_project(database, &told.project, authority).await?;
    let slug = crate::domain::values::slug::Slug::of(&told.service);
    let slug = slug.as_str();
    let existing = services::in_project(database, &project.id, slug)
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
            let made = crate::infra::repositories::services::create(
                database,
                &project.id,
                &told.service,
                &told.image,
                &[],
            )
            .await
            .map_err(|error| error.to_string())?;
            services::set_origin(database, &made.id, authority)
                .await
                .map_err(|error| error.to_string())?;
            made
        }
    };

    services::set_kind(database, &service.id, engine.kind())
        .await
        .map_err(|error| error.to_string())?;
    services::set_memory_limit(database, &service.id, Some(told.memory_limit))
        .await
        .map_err(|error| error.to_string())?;
    databases::adopt(database, &service.id, &told)
        .await
        .map_err(|error| error.to_string())?;

    // The volume and the port, which the deploy path reads rather than
    // assumes. Both convergent: a second errand finds them there.
    let keeps_data = crate::domain::entities::database::Mode::parse(&told.mode).keeps_data();
    if keeps_data
        && crate::infra::repositories::volumes::of_service(database, &service.id)
            .await
            .map_err(|error| error.to_string())?
            .is_empty()
    {
        crate::infra::repositories::volumes::create(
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
    stop_unnamed(database, config, &project, &service, &told.slots).await?;

    if told.slots.is_empty() {
        // Nothing left to hold. The rows go, and so does the copy. Safe
        // for a primary held here too, because the owner never moves one:
        // the only instruction that empties the primary's node is the
        // database being deleted, where losing it is what was asked.
        services::delete(database, &service.id)
            .await
            .map_err(|error| error.to_string())?;
        return Ok(());
    }

    // Stopped, and still held. The volume stays where it is, so starting
    // the database again resumes from the copy on this disk rather than
    // seeding a new one over the network — which for a database is the
    // difference between a restart and a base backup.
    if !told.running {
        return match container.try_resolve::<crate::infra::deploy::Deployer>() {
            Ok(deployer) => deployer
                .stop(&project, &service)
                .await
                .map_err(|error| error.to_string()),
            Err(_) => services::set_desired_state(
                database,
                &service.id,
                crate::domain::entities::service::DesiredState::Stopped,
            )
            .await
            .map_err(|error| error.to_string()),
        };
    }

    let command = crate::infra::deploy::jobs::DeployService::new(&service.id, None);
    wabot::async_jobs::run_command(container, &command)
        .await
        .map_err(|error| format!("could not queue the deployment: {error}"))?;

    tracing::info!(
        service = %service.slug,
        slots = ?told.slots,
        primary = %told.primary,
        holds_the_primary,
        "an errand asked this node to hold copies of a database"
    );
    Ok(())
}

/// Keep a store of buckets for the node that owns it.
///
/// **What lands is derived**: the rows say what the owner said, and the next
/// errand replaces them. A change to buckets or keys alone is converged into
/// the running Garage, because restarting a store to add a bucket would cut
/// every upload in flight; a new version, secret, image or ceiling needs a
/// new container, and gets a deployment.
async fn hold_store(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    told: errand::Store,
) -> Result<(), String> {
    use crate::domain::policies::garage;
    let refused = |error: crate::domain::errors::PlatformError| error.to_string();

    let project = ensure_project(database, &told.project, authority).await?;
    let slug = crate::domain::values::slug::Slug::of(&told.service);
    let existing = services::in_project(database, &project.id, slug.as_str())
        .await
        .map_err(refused)?;

    if told.slots.is_empty() {
        if let Some(service) = existing {
            stop_unnamed(database, config, &project, &service, &[]).await?;
            services::delete(database, &service.id)
                .await
                .map_err(refused)?;
        }
        return Ok(());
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
    let restart = service.image != told.image
        || service.kind != crate::domain::entities::service::Kind::Garage
        || service.memory_limit != told.memory_limit
        || service.disk_limit != told.disk_limit;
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
    services::set_disk_limit(database, &service.id, told.disk_limit)
        .await
        .map_err(refused)?;
    let secrets = crate::infra::repositories::object_stores::keep(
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

    if crate::infra::repositories::volumes::of_service(database, &service.id)
        .await
        .map_err(refused)?
        .is_empty()
    {
        crate::infra::repositories::volumes::create(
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

    let gone: Vec<String> =
        crate::infra::repositories::object_stores::buckets(database, &service.id)
            .await
            .map_err(refused)?
            .into_iter()
            .map(|bucket| bucket.name.as_str().to_string())
            .filter(|name| !told.buckets.iter().any(|told| &told.name == name))
            .collect();
    let (buckets, keys) = store_contents(&service.id, &told);
    crate::infra::repositories::object_stores::replace_contents(
        database,
        &service.id,
        buckets,
        keys,
    )
    .await
    .map_err(refused)?;

    replicas::ensure_slots(database, &service.id, &told.slots)
        .await
        .map_err(refused)?;
    stop_unnamed(database, config, &project, &service, &told.slots).await?;

    // Checked once the copy's row exists, so the refusal has somewhere to
    // land that travels home: the owner reads it on its own page.
    if told.running && !crate::infra::node::settings::buckets_enabled(database).await {
        return Err(garage::OFF.into());
    }

    if !told.running {
        return match container.try_resolve::<crate::infra::deploy::Deployer>() {
            Ok(deployer) => deployer
                .stop(&project, &service)
                .await
                .map_err(|error| error.to_string()),
            Err(_) => services::set_desired_state(
                database,
                &service.id,
                crate::domain::entities::service::DesiredState::Stopped,
            )
            .await
            .map_err(refused),
        };
    }

    // Garage refuses to delete a bucket that holds an object, so one its
    // owner deleted on a report that said it was empty, and that took an
    // upload since, stays here holding it — named, rather than lost.
    let mut kept = Vec::new();
    if let (false, Ok(admin)) = (
        gone.is_empty(),
        crate::infra::garage::admin_for(database, &service.id).await,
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

    let running = crate::infra::garage::running_here(database, &service.id)
        .await
        .is_some();
    if restart || secrets || !running {
        let command = crate::infra::deploy::jobs::DeployService::new(&service.id, None);
        wabot::async_jobs::run_command(container, &command)
            .await
            .map_err(|error| format!("could not queue the deployment: {error}"))?;
        tracing::info!(service = %service.slug, "an errand asked this node to keep a store");
        return kept;
    }
    crate::infra::garage::converge_if_running(database, &service.id)
        .await
        .map_err(|reason| format!("the store did not take its buckets and keys: {reason}"))?;
    kept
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

/// Answer for a name here, proxying to the replicas the errand named.
///
/// **The claim comes first.** A name belongs to one authority, and a
/// second claim is refused rather than merged — two nodes pointing one
/// hostname at different backends is not a conflict anything can
/// resolve, and choosing silently would make the wrong backend look
/// like the right one. The refusal names who holds it, which is the
/// only outcome somebody can act on. This is what the `claim` table
/// from phase 0 was written for.
///
/// Re-claiming a name this authority already holds succeeds: an errand
/// sent twice must not fail the second time.
async fn serve_name(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    edge: errand::Edge,
) -> Result<(), String> {
    if edge.hostname.trim().is_empty() {
        return Err("that errand names no hostname".into());
    }

    match crate::infra::network::claim(database, &edge.hostname, Some(authority))
        .await
        .map_err(|error| error.to_string())?
    {
        Ok(()) => {}
        Err(refused) => return Err(refused.to_string()),
    }

    // Who else answers for this name, and what to reach them with.
    //
    // **Before the route**, because it is what makes the certificate
    // possible: an HTTP-01 token lives in the ordering node's own table,
    // and without these this node would order alone for a name the
    // authority may ask somebody else about. Learned narrowly —
    // `learn_peer` fills in an address, a key and an authority and
    // touches no judgement about the node — because a co-edge may be a
    // machine this one already knows well.
    for peer in &edge.peers {
        if let Err(error) = crate::infra::network::learn_peer(
            database,
            &peer.node_id,
            &peer.name,
            &peer.overlay_ip,
            &peer.public_key,
            &peer.ca_pem,
        )
        .await
        {
            tracing::warn!(%error, node = %peer.node_id, "could not record a co-edge");
        }
    }
    let peer_ids: Vec<String> = edge.peers.iter().map(|peer| peer.node_id.clone()).collect();
    if let Err(error) =
        crate::infra::repositories::edges::remember_peers(database, &edge.hostname, &peer_ids).await
    {
        tracing::warn!(%error, hostname = %edge.hostname, "could not record who else serves it");
    }
    if let Some(secret) = &edge.secret {
        if let Err(error) =
            crate::infra::repositories::edges::accept_secret(database, &edge.hostname, secret).await
        {
            tracing::warn!(%error, hostname = %edge.hostname, "could not store the relay secret");
        }
    }
    // And the session those addresses need. The interface compares before
    // it rebuilds — a restart must not cost a healthy overlay its keys —
    // so this is a no-op on every pass that learned nothing new.
    if !edge.peers.is_empty() {
        if let Err(error) = crate::infra::network::tunnel::ensure(database, config).await {
            tracing::warn!(%error, "could not add the co-edges to the overlay");
        }
    }

    let upstreams: Vec<std::net::SocketAddr> = edge
        .upstreams
        .iter()
        .filter_map(|address| match address.parse() {
            Ok(parsed) => Some(parsed),
            Err(_) => {
                tracing::warn!(%address, "upstream skipped: not an address");
                None
            }
        })
        .collect();

    // Nothing to send it to is not a route. Answering 404 is truthful;
    // a name pointing at an empty list is a hung request waiting to
    // happen.
    if upstreams.is_empty() {
        crate::infra::edge::routes::forget_for_other(database, &edge.hostname)
            .await
            .map_err(|error| error.to_string())?;
        crate::infra::network::release(database, &edge.hostname)
            .await
            .map_err(|error| error.to_string())?;
        reload_routes(container).await;
        return Ok(());
    }

    // `None` for the service: there is no local service behind this
    // name, and that absence is exactly what stops the local sync from
    // pruning the row — see `routes::retain_proxies`.
    let upstream = match (&edge.redirect_to, &edge.s3_public) {
        (Some(target), _) => crate::infra::edge::routes::Upstream::Redirect(target.clone()),
        (None, Some(public)) => crate::infra::edge::routes::Upstream::S3 {
            api: upstreams,
            public: public
                .iter()
                .filter_map(|address| address.parse().ok())
                .collect(),
        },
        (None, None) => crate::infra::edge::routes::Upstream::Proxy(upstreams),
    };
    let allowed: Option<Vec<ipnet::IpNet>> = edge
        .allowed
        .as_ref()
        .map(|lines| crate::infra::repositories::allowlists::uncarried(&lines.join(",")));
    crate::infra::edge::routes::upsert_for_other(
        database,
        &edge.hostname,
        &upstream,
        allowed.as_deref(),
    )
    .await
    .map_err(|error| error.to_string())?;

    reload_routes(container).await;

    tracing::info!(
        hostname = %edge.hostname,
        upstreams = edge.upstreams.len(),
        %authority,
        "serving a name for another node"
    );
    Ok(())
}

/// Answer DNS for a zone another node administers, or stop.
///
/// A record this version cannot read is left out with a line in the log
/// rather than refusing the zone: a newer owner may write a kind this node
/// has never heard of, and the rest of the zone is still worth answering.
async fn keep_certificate(
    database: &SqliteDatabase,
    container: &Container,
    authority: &str,
    certificate: errand::Certificate,
) -> Result<(), String> {
    if certificate.database {
        return keep_database_certificate(database, container, authority, certificate).await;
    }
    let holder = crate::infra::network::claimed_by(database, &certificate.name)
        .await
        .map_err(|error| error.to_string())?;
    if holder.as_deref() != Some(authority) {
        return Err(format!(
            "this node does not answer for {} on behalf of the node that sent its certificate",
            certificate.name
        ));
    }
    let stored = crate::infra::edge::certs::received(
        &certificate.name,
        &certificate.cert_pem,
        &certificate.key_pem,
    )
    .map_err(|error| error.to_string())?;
    crate::infra::edge::certs::save(database, &stored)
        .await
        .map_err(|error| error.to_string())?;
    if let Ok(resolver) = container.try_resolve::<crate::infra::edge::certs::CertResolver>() {
        let all = crate::infra::edge::certs::load_all(database)
            .await
            .map_err(|error| error.to_string())?;
        resolver.replace(&all).map_err(|error| error.to_string())?;
    }
    tracing::info!(name = %certificate.name, %authority, "serving a certificate sent by another node");
    Ok(())
}

/// The certificate a database's primary presents here, from the node that
/// owns it.
///
/// Admitted only for a database that node placed here, under the name this
/// node computes for it — so no node hands another's database a
/// certificate, and one for a name that changed waits for the instruction
/// that changed it rather than being kept under the old one. Refused, it is
/// sent again: `queue_if_changed` repeats a refusal.
///
/// Handed to the running server by the renewal pass, which signals it,
/// after the authorities inside this node's containers are rewritten — a
/// client here has to hold the owner's before the server presents what the
/// owner signed.
async fn keep_database_certificate(
    database: &SqliteDatabase,
    container: &Container,
    authority: &str,
    certificate: errand::Certificate,
) -> Result<(), String> {
    let projects = crate::infra::repositories::projects::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let mut held = false;
    for service in services::all(database, None)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|service| service.kind.is_database())
        .filter(|service| service.origin_node_id.as_deref() == Some(authority))
    {
        let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
            continue;
        };
        let names = crate::infra::deploy::certificate_names(database, project, &service).await;
        if names.first() == Some(&certificate.name) {
            held = true;
            break;
        }
    }
    if !held {
        return Err(format!(
            "this node holds no database called {} for the node that sent its certificate",
            certificate.name
        ));
    }
    let stored = crate::infra::edge::certs::received(
        &certificate.name,
        &certificate.cert_pem,
        &certificate.key_pem,
    )
    .map_err(|error| error.to_string())?;
    crate::infra::edge::certs::save(database, &stored)
        .await
        .map_err(|error| error.to_string())?;
    if let Ok(deployer) = container.try_resolve::<crate::infra::deploy::Deployer>() {
        tokio::spawn(async move {
            deployer.sync_hosts().await;
            if let Err(error) = deployer.refresh_certificates().await {
                tracing::warn!(%error, "could not hand a database its certificate");
            }
        });
    }
    tracing::info!(name = %certificate.name, %authority, "keeping a database certificate sent by its owner");
    Ok(())
}

async fn serve_zone(
    database: &SqliteDatabase,
    container: &Container,
    authority: &str,
    zone: errand::Zone,
) -> Result<(), String> {
    use crate::domain::values::record_data::{RecordData, RecordKind};
    use crate::domain::values::record_name::RecordName;
    use crate::domain::values::zone_name::ZoneName;
    use crate::infra::repositories::zones;

    let name = ZoneName::parse(&zone.name).map_err(str::to_string)?;
    if zone.withdrawn {
        zones::forget_received(database, &name, authority)
            .await
            .map_err(|error| error.to_string())?;
        crate::infra::dns::reload(container, database).await;
        return Ok(());
    }

    let mut records = Vec::new();
    for record in &zone.records {
        let parsed = RecordName::parse(&record.name, &name).and_then(|at| {
            let kind = RecordKind::parse(&record.kind)?;
            let priority = record.priority.map(|priority| priority.to_string());
            let data = RecordData::parse(kind, &record.value, priority.as_deref())?;
            Ok((at, data, record.ttl))
        });
        match parsed {
            Ok(record) => records.push(record),
            Err(reason) => {
                tracing::warn!(zone = %name, record = %record.name, %reason, "a record left out")
            }
        }
    }

    zones::replace_received(
        database,
        zones::Received {
            name: &name,
            authority,
            serial: zone.serial,
            default_ttl: zone.default_ttl,
            records,
            name_servers: &zone.name_servers,
        },
    )
    .await
    .map_err(|error| error.to_string())?;
    crate::infra::dns::reload(container, database).await;

    tracing::info!(zone = %name, serial = zone.serial, %authority, "answering DNS for another node");
    Ok(())
}

/// Put the table the listener reads in step with the rows.
///
/// Writing the route row is not serving the name: the edge answers from
/// a table held in memory, and until something reloads it the node keeps
/// proxying to whatever it had. It took a restart to see that — the row
/// was right the whole time and the requests were going somewhere else
/// entirely.
///
/// The deployer out of the container, not a new one: a `Deployer::new`
/// has no handle on the live table, so it would write the database again
/// and change nothing. A node with no deployer registered has no
/// listener either, which is every test in this file.
async fn reload_routes(container: &Container) {
    match container.try_resolve::<crate::infra::deploy::Deployer>() {
        Ok(deployer) => deployer.sync_routes().await,
        Err(_) => tracing::debug!("no deployer here; the routes stay as they are"),
    }
}

/// Stop every copy of this service here that the errand did not name.
///
/// The rows go with the containers. A replica this node is no longer
/// asked to run is not evicted — nobody threw it out, the node that
/// placed it changed its mind — so there is nothing to report and
/// nothing to keep.
async fn stop_unnamed(
    database: &SqliteDatabase,
    config: &Config,
    project: &crate::domain::entities::project::Project,
    service: &crate::domain::entities::service::Service,
    slots: &[u32],
) -> Result<(), String> {
    let deployer =
        crate::infra::deploy::Deployer::new(std::sync::Arc::new(database.clone()), config);

    for replica in replicas::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .filter(|replica| replica.is_here() && !slots.contains(&replica.slot))
    {
        // The row, the container and — for a standby — the directory
        // it held: a slot this node is given again later has to arrive
        // as a fresh copy of the primary, not as what the last one left
        // behind.
        deployer
            .forget_replica(project, service, &replica)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The project named by the errand, made if this node has never heard
/// of it.
async fn ensure_project(
    database: &SqliteDatabase,
    name: &str,
    authority: &str,
) -> Result<crate::domain::entities::project::Project, String> {
    let existing = crate::infra::repositories::projects::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|project| project.name == name);

    // A project this node made itself, with a name an errand happens to
    // match, is **not** the errand's to use. Refused rather than
    // adopted: quietly marking somebody's own project as foreign would
    // take their own work away from them, and it is exactly the kind of
    // thing nobody would look for afterwards.
    //
    // **And two organisations cannot both land one here**, which is a
    // limit rather than a bug and is worth knowing where somebody will
    // look for it. The name is matched across the whole node, so the
    // second is refused with a sentence naming who holds the first — it
    // is never merged, which is the outcome that would actually lose
    // work. Lifting it means the project *slug* becoming unique per
    // organisation instead of per node, and the slug is what every URL
    // in this console addresses a project by: `/projects/orders` would
    // stop naming one thing. That is a change to how the console is
    // addressed, not a change here.
    if let Some(project) = existing {
        return match project.origin_node_id.as_deref() {
            Some(origin) if origin == authority => Ok(project),
            None => Err(format!(
                "this node already has a project called {name:?} of its own"
            )),
            Some(other) => Err(format!(
                "this node already has a project called {name:?}, from {other}"
            )),
        };
    }

    let project = crate::infra::repositories::projects::create(database, name)
        .await
        .map_err(|error| error.to_string())?;
    crate::infra::repositories::projects::set_origin(database, &project.id, authority)
        .await
        .map_err(|error| error.to_string())?;
    // Read back, so what is returned carries the origin it was just
    // given rather than the `None` `create` handed out.
    crate::infra::repositories::projects::find(database, &project.id)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "the project vanished as it was made".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The directory names who may open a door into the project here, so
    /// a node that could write the directory of a project it did not place
    /// could let itself in.
    #[tokio::test]
    async fn a_directory_is_kept_only_from_the_node_that_placed_the_project() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        crate::infra::repositories::projects::set_origin(&database, &project.id, "nd-owner")
            .await
            .expect("origin");
        let said = |members: &[&str]| Errand {
            id: "er-directory".into(),
            kind: Kind::Directory,
            payload: serde_json::json!({
                "project": "shop",
                "members": members,
                "services": [{"service": "orders", "ports": [5432], "primary_slot": 1,
                              "copies": [{"node": "10.42.0.9", "slot": 1}]}],
            }),
        };
        let kept = || crate::infra::repositories::directories::of_project(&database, &project.id);

        let refused = carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-stranger",
            said(&["10.42.0.5"]),
        )
        .await;
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(kept().await.expect("query"), None);

        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-owner",
            said(&["10.42.0.2", "10.42.0.9"]),
        )
        .await
        .expect("kept");
        let directory = kept().await.expect("query").expect("a directory");
        assert_eq!(directory.members, vec!["10.42.0.2", "10.42.0.9"]);
    }

    #[tokio::test]
    async fn a_holder_goes_by_the_owners_destinations_and_closes_on_a_list_it_cannot_read() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        crate::infra::repositories::projects::set_origin(&database, &project.id, "nd-owner")
            .await
            .expect("origin");
        let said = |egress: Option<&str>| Errand {
            id: "er-directory".into(),
            kind: Kind::Directory,
            payload: serde_json::json!({
                "project": "shop",
                "members": ["10.42.0.2", "10.42.0.9"],
                "services": [],
                "egress": egress,
            }),
        };
        let held = || egress::of_project(&database, &project.id);
        let config = Config::default();
        let container = Container::new();
        let from_owner = |errand| carry_out(&database, &config, &container, "nd-owner", errand);

        from_owner(said(Some("203.0.113.0/24:443")))
            .await
            .expect("kept");
        assert_eq!(held().await.expect("read").text(), "203.0.113.0/24:443");

        from_owner(said(None)).await.expect("a withdrawal");
        assert_eq!(
            held().await.expect("read").text(),
            "203.0.113.0/24:443",
            "a withdrawal says nothing about where the project may go"
        );

        let refused = from_owner(said(Some("api.example.com:https")))
            .await
            .expect_err("a list it cannot read");
        assert!(refused.contains("nothing of it leaves"), "{refused}");
        assert!(held().await.expect("read").is_empty());
    }

    /// An exit holds no copy, so nothing else would have told it the
    /// project exists: the directory makes it, and only on a node that agreed
    /// to carry that node's projects.
    #[tokio::test]
    async fn an_exit_learns_the_project_it_carries_only_from_a_node_it_carries_for() {
        use crate::domain::values::capability::Capability;
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let me = crate::infra::network::ensure_hub(&database, &Config::default())
            .await
            .expect("hub")
            .overlay_ip
            .expect("an overlay address");
        let said = Errand {
            id: "er-directory".into(),
            kind: Kind::Directory,
            payload: serde_json::json!({
                "project": "shop",
                "members": ["10.42.0.9"],
                "services": [],
                "egress": "0.0.0.0/0",
                "exits": [me.clone()],
            }),
        };
        let config = Config::default();
        let container = Container::new();
        let shop = || async {
            crate::infra::repositories::projects::all(&database)
                .await
                .expect("query")
                .into_iter()
                .find(|project| project.name == "shop")
        };

        let refused = carry_out(&database, &config, &container, "nd-owner", said.clone()).await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|reason| reason.contains("does not carry")),
            "{refused:?}"
        );
        assert!(shop().await.is_none());

        crate::infra::network::capability::set_provides(&database, Capability::Exit, true)
            .await
            .expect("provided");
        crate::infra::network::capability::grant(&database, "nd-owner", &[Capability::Exit])
            .await
            .expect("granted");
        carry_out(&database, &config, &container, "nd-owner", said)
            .await
            .expect("kept");
        let project = shop().await.expect("made");
        assert_eq!(project.origin_node_id.as_deref(), Some("nd-owner"));
        assert_eq!(
            egress::exits_of(&database, &project.id)
                .await
                .expect("read"),
            vec![me.parse::<std::net::Ipv4Addr>().expect("an address")]
        );
        let directory = crate::infra::repositories::directories::of_project(&database, &project.id)
            .await
            .expect("read")
            .expect("kept with no service in it");
        assert_eq!(directory.members, vec!["10.42.0.9"]);
    }

    /// **What an authority grants a member reaches the member.** It was
    /// written once, from the join token, and never again: an authority
    /// that granted `edge` afterwards was never offered for a name on the
    /// member, and one that withdrew `host` went on being sent copies it
    /// refused. Reported by Jorge, granting a joined node `edge`.
    #[tokio::test]
    async fn what_an_authority_allows_this_node_is_heard_in_its_answer() {
        use crate::domain::values::capability::Capability;
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::save(
            &database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-up".into(),
                name: "up.example".into(),
                kind: crate::infra::network::Kind::Public,
                overlay_ip: Some("10.42.0.1".into()),
                public_key: None,
                endpoint: Some("up.example:443".into()),
                allows: vec![Capability::Host],
                is_self: false,
                last_seen_at: None,
                ca_pem: None,
            },
        )
        .await
        .expect("saved");
        let allows = || async {
            crate::infra::network::find(&database, "nd-up")
                .await
                .expect("query")
                .expect("there")
                .allows
        };
        let answer = |allows: Option<&str>| super::super::api::Heard {
            settled: true,
            allows: allows.map(str::to_string),
        };

        hear(&database, "nd-up", &answer(Some("host,edge"))).await;
        assert_eq!(allows().await, vec![Capability::Host, Capability::Edge]);

        hear(&database, "nd-up", &answer(None)).await;
        assert_eq!(
            allows().await,
            vec![Capability::Host, Capability::Edge],
            "an older authority's answer took away what it had said"
        );

        hear(&database, "nd-up", &answer(Some(""))).await;
        assert!(allows().await.is_empty(), "withdrawing everything is news");
    }

    /// An errand addressed to an *authority* was asked for by nobody:
    /// collection asks a node's authorities, so the one direction with
    /// no path was a joined node saying "you do this". Five days of it
    /// on the Alpine test node, for a name the Ubuntu node was never
    /// told to answer for.
    ///
    /// Handed over now, and settled on the strength of the answer —
    /// which says the far node has it, not that it is done. This is the
    /// one direction where the asker cannot be told how it went,
    /// because the asker is the one that dials.
    #[tokio::test]
    async fn an_errand_for_an_authority_is_handed_to_it() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let container = Container::new();

        crate::infra::network::ensure_self(&database, &config)
            .await
            .expect("self");
        // An authority with an endpoint that does not answer, which is
        // the case this has to be safe in: nothing is lost and the next
        // pass tries again.
        crate::infra::network::save(
            &database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-up".into(),
                name: "up.example".into(),
                kind: crate::infra::network::Kind::Public,
                overlay_ip: Some("10.42.0.1".into()),
                public_key: None,
                endpoint: Some("127.0.0.1:1".into()),
                allows: Vec::new(),
                is_self: false,
                last_seen_at: None,
                ca_pem: None,
            },
        )
        .await
        .expect("saved");
        crate::infra::network::grant(&database, "nd-up", "s3cret")
            .await
            .expect("authority");

        errand::queue(
            &database,
            "nd-up",
            Kind::Edge,
            &serde_json::json!({ "hostname": "api.example.com", "upstreams": [] }),
        )
        .await
        .expect("queued");

        // The authority is unreachable, so nothing is handed over and
        // nothing is thrown away.
        run_once(&database, &config, &container).await;
        assert_eq!(
            errand::waiting(&database, "nd-up")
                .await
                .expect("query")
                .len(),
            1,
            "an authority that cannot be reached keeps its errand pending"
        );
    }

    /// An errand a node queues for itself was never collected: the pass
    /// asks this node's *authorities*, and a node that takes
    /// instructions from nobody has none. Being an edge is a row like
    /// any other — including for the node that owns the service — so
    /// the console writes one of these whenever somebody ticks this
    /// node's own box, and one has been sitting on the Ubuntu test node
    /// since this morning with an empty upstream list, which is a
    /// withdrawal that never happened.
    #[tokio::test]
    async fn a_node_carries_out_the_errands_it_queued_for_itself() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let container = Container::new();

        crate::infra::network::ensure_self(&database, &config)
            .await
            .expect("self");
        let me = crate::infra::network::me(&database)
            .await
            .expect("query")
            .expect("there");

        errand::queue(
            &database,
            &me.id,
            Kind::Edge,
            &serde_json::json!({ "hostname": "api.example.com", "upstreams": [] }),
        )
        .await
        .expect("queued");

        assert_eq!(
            errand::waiting(&database, &me.id)
                .await
                .expect("query")
                .len(),
            1,
            "queued for this node itself"
        );

        // No authority, so the ordinary pass has nobody to ask — which
        // is exactly the case that left this pending for ever.
        let settled = run_once(&database, &config, &container).await;
        assert_eq!(settled, 1, "it carried out its own");
        assert!(
            errand::waiting(&database, &me.id)
                .await
                .expect("query")
                .is_empty(),
            "and settled it, so the next pass has nothing to do"
        );
    }

    /// A copy placed on another node is reached through a port on that
    /// node's overlay address, and that port can only be opened if the
    /// node knows what the container listens on. The errand carried the
    /// field and nothing filled it, so the copy ran and nothing could
    /// reach it — which is the whole point of placing it.
    ///
    /// No hostname and not published, deliberately: the name belongs to
    /// the node that placed this, and answering for it here would be
    /// two nodes claiming one.
    #[tokio::test]
    async fn a_hosted_copy_knows_what_its_container_listens_on() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        // The precondition the whole phase is about: an errand from a
        // node this one never agreed to host for is refused before it
        // is even read.
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");

        let order = Errand {
            id: "er-one".into(),
            kind: Kind::Host,
            payload: serde_json::json!({
                "project": "shared",
                "service": "web",
                "image": "registry.example/web@sha256:abc",
                "registry": "registry.example",
                "username": "errand",
                "secret": "s3cret",
                "port": 80,
                "slots": [3],
            }),
        };
        // The deployment cannot run — there is no containerd here — but
        // the rows it is queued from are written before that.
        let _ = carry_out(&database, &Config::default(), &container, "nd-a", order).await;

        let service = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("the errand made one");
        let declared = ports::of_service(&database, &service.id)
            .await
            .expect("ports")
            .pop()
            .expect("it knows what to bind");

        assert_eq!(declared.container_port, 80);
        assert!(declared.hostname.is_none(), "the name is not this node's");
        assert!(declared.host_port.is_none(), "nothing published it here");
    }

    /// Every port the owner reaches is declared, so each gets its own
    /// overlay port: `port` alone left a published SSH port with nothing
    /// bound for it on the node running the copy.
    #[tokio::test]
    async fn a_hosted_copy_declares_every_port_the_owner_reaches() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");

        let order = Errand {
            id: "er-ports".into(),
            kind: Kind::Host,
            payload: serde_json::json!({
                "project": "lab",
                "service": "devbox",
                "image": "registry.example/devbox@sha256:abc",
                "registry": "registry.example",
                "port": 3000,
                "ports": [3000, 2222],
                "slots": [1],
            }),
        };
        let _ = carry_out(&database, &Config::default(), &container, "nd-a", order).await;

        let service = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("the errand made one");
        let mut declared = ports::of_service(&database, &service.id)
            .await
            .expect("ports");
        declared.sort_by_key(|port| port.container_port);

        assert_eq!(
            declared
                .iter()
                .map(|port| port.container_port)
                .collect::<Vec<_>>(),
            vec![2222, 3000]
        );
        assert!(
            declared.iter().all(|port| port.host_port.is_none()),
            "the owner's address publishes them, not this node's"
        );
    }

    /// The volumes the owner declares are this node's to mount, and one the
    /// owner drops stops being mounted while what it holds stays on disk.
    #[tokio::test]
    async fn a_hosted_copy_keeps_the_volumes_its_owner_declares() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");
        let order = |id: &str, volumes: serde_json::Value| Errand {
            id: id.into(),
            kind: Kind::Host,
            payload: serde_json::json!({
                "project": "lab",
                "service": "devbox",
                "image": "registry.example/devbox@sha256:abc",
                "registry": "registry.example",
                "slots": [1],
                "volumes": volumes,
            }),
        };
        let kept = |database: SqliteDatabase| async move {
            let service = services::all(&database, None)
                .await
                .expect("services")
                .pop()
                .expect("the errand made one");
            crate::infra::repositories::volumes::of_service(&database, &service.id)
                .await
                .expect("volumes")
                .into_iter()
                .map(|volume| (volume.name, volume.path))
                .collect::<Vec<_>>()
        };

        let both = serde_json::json!([
            { "name": "dev", "path": "/home/dev" },
            { "name": "keys", "path": "/etc/ssh/keys" },
        ]);
        let _ = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            order("er-1", both.clone()),
        )
        .await;
        let _ = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            order("er-2", both),
        )
        .await;
        assert_eq!(
            kept(database.clone()).await,
            vec![
                ("keys".to_string(), "/etc/ssh/keys".to_string()),
                ("dev".to_string(), "/home/dev".to_string()),
            ],
            "carried out twice, it means what it meant once"
        );

        let _ = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            order(
                "er-3",
                serde_json::json!([{ "name": "home", "path": "/home/dev" }]),
            ),
        )
        .await;
        assert_eq!(
            kept(database.clone()).await,
            vec![("home".to_string(), "/home/dev".to_string())]
        );
    }

    /// A stop has to arrive as a stop, not as a removal.
    ///
    /// `slots: []` already meant "take this service off that machine" and
    /// deletes the rows there, so the owner had no way to say "stop it and
    /// keep it" — and said nothing at all, which is how a service the
    /// console showed as stopped went on serving traffic somewhere else.
    /// Found by Jorge on the test nodes.
    ///
    /// What this pins is the difference: the rows survive and the intent
    /// is recorded here, so the copies come back in the same slots, with
    /// their volumes, when the owner starts the service again.
    #[tokio::test]
    async fn a_stopped_service_is_stopped_here_and_kept() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");

        let placed = serde_json::json!({
            "project": "shared",
            "service": "web",
            "image": "registry.example/web@sha256:abc",
            "registry": "registry.example",
            "port": 80,
            "slots": [3],
        });
        let _ = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-placed".into(),
                kind: Kind::Host,
                payload: placed.clone(),
            },
        )
        .await;

        let service = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("the errand made one");
        assert_eq!(
            service.desired_state,
            crate::domain::entities::service::DesiredState::Running
        );

        let mut stopped = placed;
        stopped["running"] = serde_json::json!(false);
        let _ = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-stopped".into(),
                kind: Kind::Host,
                payload: stopped,
            },
        )
        .await;

        let after = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("the service is still here");
        assert_eq!(
            after.desired_state,
            crate::domain::entities::service::DesiredState::Stopped,
            "a stop the local reconciliation will read"
        );
        assert_eq!(
            replicas::of_service(&database, &after.id)
                .await
                .expect("replicas")
                .len(),
            1,
            "the placement survives a stop — only `slots: []` takes it away"
        );
    }

    /// A node holding nothing still has something to say: where the
    /// world can dial it. The report used to be skipped when it carried
    /// no replicas, which was true of the only thing in it at the time
    /// — and it meant a node that had never been given work stayed
    /// private on its authority for ever, so it could never be chosen
    /// as an edge, which is the one thing that field exists for.
    #[tokio::test]
    async fn a_node_holding_nothing_still_says_where_it_can_be_reached() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::node::settings::set_domain(&database, Some("alpine.example"))
            .await
            .expect("domain");
        crate::infra::network::ensure_self(&database, &Config::default())
            .await
            .expect("self");

        // No deployer registered, which is what a test has and what a node
        // whose containerd will not answer has: the report is still worth
        // sending, and the memory figures are simply absent.
        let report = report_for(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-authority",
        )
        .await
        .expect("report");

        assert!(report.replicas.is_empty(), "nothing was placed here");
        assert_eq!(report.endpoint.as_deref(), Some("alpine.example:443"));
    }

    /// A grant is only a decision until something checks it. Without
    /// this the terms screen is decoration: a node could tick nothing
    /// and the errands would be carried out anyway.
    ///
    /// Refused with the reason, which travels back to the other node's
    /// errand row — so the operator who chose this reads their own
    /// choice quoted at them rather than guessing at a silence. It is
    /// also how a node says "I revoked that" with no message of its
    /// own.
    #[tokio::test]
    async fn an_errand_this_node_never_agreed_to_is_refused() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        // It agreed to serve names, and to nothing else.
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Edge],
        )
        .await
        .expect("grant");

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Host,
                payload: serde_json::json!({ "project": "anything" }),
            },
        )
        .await
        .expect_err("refused");

        assert!(error.contains("has not agreed to `host`"), "{error}");
        assert!(
            services::all(&database, None)
                .await
                .expect("services")
                .is_empty(),
            "it was refused before anything was written"
        );
    }

    /// Looking after the machine is its own consent.
    ///
    /// A node that agreed to run somebody's containers did not agree to
    /// let them decide which binary it runs — the two are not the same
    /// favour, which is the whole reason `manage` is a capability of its
    /// own rather than something `host` carries.
    #[tokio::test]
    async fn a_node_that_never_agreed_to_be_managed_refuses_and_says_so() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");

        for (kind, payload) in [
            (Kind::Manage, serde_json::json!({ "version": "v9.9.9" })),
            (Kind::Command, serde_json::json!({ "action": "restart" })),
        ] {
            let error = carry_out(
                &database,
                &Config::default(),
                &container,
                "nd-a",
                Errand {
                    id: "er-1".into(),
                    kind,
                    payload,
                },
            )
            .await
            .expect_err("refused");
            assert!(error.contains("has not agreed to `manage`"), "{error}");
        }
    }

    /// An imperative is obeyed once, and the errand's id is what says so.
    ///
    /// **The one place the ledger decides.** Every other instruction here
    /// is desired state and asks about the thing rather than the history;
    /// nothing about restarting is like that, and the process it kills is
    /// the one that would have reported the errand settled — so being
    /// collected again is the ordinary path and not a corner.
    #[tokio::test]
    async fn an_imperative_errand_obeyed_once_is_not_obeyed_again() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let action = errand::Action::BackUp;

        // The ledger and not the doing: `do_once` restarts the process or
        // spawns a backup, and a test that did either would be testing
        // the machine it runs on — and the backup flag is process-wide,
        // so it would flake the test that asserts nothing is running.
        assert!(!already_obeyed(&database, action, "er-once")
            .await
            .expect("read"));

        note_obeyed(&database, action, "er-once")
            .await
            .expect("noted");
        assert!(
            already_obeyed(&database, action, "er-once")
                .await
                .expect("read"),
            "the same asking is not obeyed twice"
        );
        assert!(
            !already_obeyed(&database, action, "er-twice")
                .await
                .expect("read"),
            "and a new asking is a new errand, considered on its own merits"
        );
        // Per action, not one flag for all of them.
        assert!(
            !already_obeyed(&database, errand::Action::Restart, "er-once")
                .await
                .expect("read"),
            "one action's ledger says nothing about another's"
        );
    }

    /// An action a newer node knows about is a value this one can refuse
    /// with a sentence, rather than a body it cannot parse.
    #[tokio::test]
    async fn an_action_this_version_does_not_know_is_refused_with_a_reason() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let command: errand::Command =
            serde_json::from_value(serde_json::json!({ "action": "reformat-the-disk" }))
                .expect("read as a value");
        assert_eq!(command.action, errand::Action::Unknown);

        let error = do_once(&database, &Config::default(), "er-1", command.action)
            .await
            .expect_err("refused");
        assert!(error.contains("older than that instruction"), "{error}");
    }

    /// Revoking a grant must not block the message that cleans up after
    /// it. Consent is for taking work on, not for putting it down.
    ///
    /// This shipped and was found on a node. The owner dropped Alpine
    /// as an edge and correctly sent the empty-upstream errand; Alpine
    /// had just revoked `edge`, so it refused the one instruction that
    /// would have released the claim — leaving the name held, the route
    /// in place, and a certificate ordered for it twice a day against
    /// an authority that locks the account after five failures.
    #[tokio::test]
    async fn a_name_can_be_taken_back_from_a_node_that_revoked_the_grant() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();

        // It agreed once, and the name was claimed under that.
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Edge],
        )
        .await
        .expect("grant");
        carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Edge,
                payload: serde_json::json!({
                    "hostname": "shop.example",
                    "upstreams": ["10.42.0.1:30001"],
                }),
            },
        )
        .await
        .expect("served");
        assert_eq!(
            crate::infra::network::claimed_for_others(&database)
                .await
                .expect("claims"),
            vec!["shop.example".to_string()]
        );

        // Then it changed its mind, and the owner is telling it to stop.
        crate::infra::network::capability::grant(&database, "nd-a", &[])
            .await
            .expect("revoke");
        carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-2".into(),
                kind: Kind::Edge,
                payload: serde_json::json!({ "hostname": "shop.example", "upstreams": [] }),
            },
        )
        .await
        .expect("a withdrawal needs no permission");

        assert!(
            crate::infra::network::claimed_for_others(&database)
                .await
                .expect("claims")
                .is_empty(),
            "the name is still held, so a certificate is still ordered for it"
        );
    }

    /// And the other direction: withdrawing is free, taking on is not.
    /// A revoked grant must still refuse an errand that asks this node
    /// to *start* answering for a name.
    #[tokio::test]
    async fn a_revoked_grant_still_refuses_a_name_it_is_asked_to_serve() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Edge,
                payload: serde_json::json!({
                    "hostname": "shop.example",
                    "upstreams": ["10.42.0.1:30001"],
                }),
            },
        )
        .await
        .expect_err("refused");

        assert!(error.contains("has not agreed to `edge`"), "{error}");
        assert!(crate::infra::network::claimed_for_others(&database)
            .await
            .expect("claims")
            .is_empty());
    }

    /// An instruction this version does not know is refused with a
    /// reason, not dropped. The authority learns that this node is the
    /// old one, which is something somebody can act on — an errand that
    /// vanishes is not.
    #[tokio::test]
    async fn an_instruction_from_the_future_is_refused_with_a_reason() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-authority",
            Errand {
                id: "er-1".into(),
                kind: Kind::Unknown,
                payload: serde_json::json!({}),
            },
        )
        .await
        .expect_err("refused");

        assert!(error.contains("older"), "{error}");
    }

    /// A name belongs to one authority, and this is where phase 0's
    /// An edge errand teaches this node who else answers for the name.
    ///
    /// **Without this it cannot get a certificate.** A public authority
    /// fetches the HTTP-01 token from whichever address the name resolves
    /// to, and the token lives in the ordering node's own table — so every
    /// co-edge has to be reachable *before* the authority is told to look.
    /// Two nodes enrolled by the same authority have never heard of each
    /// other, which is why the set travels rather than being looked up.
    #[tokio::test]
    async fn an_edge_errand_says_who_else_answers_for_the_name() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-owner",
            errand::Edge {
                hostname: "app.example.com".into(),
                upstreams: vec!["10.42.0.3:30000".into()],
                peers: vec![errand::Peer {
                    node_id: "nd-sibling".into(),
                    name: "alpine".into(),
                    overlay_ip: "10.42.0.7".into(),
                    public_key: "0hEr0DzTvMDTRfPPmYFCVCQ1cA0nnUnP+2fFqZBBBGQ=".into(),
                    ca_pem:
                        "-----BEGIN CERTIFICATE-----\nnot a real one\n-----END CERTIFICATE-----\n"
                            .into(),
                }],
                secret: Some("the-shared-secret".into()),
                redirect_to: None,
                allowed: None,
                s3_public: None,
            },
        )
        .await
        .expect("served");

        // The peer is reachable: an address, a key, and the authority that
        // vouches for its certificate — `call::to_node` verifies rather
        // than merely encrypting, so the last one is not optional.
        let sibling = crate::infra::network::find(&database, "nd-sibling")
            .await
            .expect("query")
            .expect("learned");
        assert_eq!(sibling.overlay_ip.as_deref(), Some("10.42.0.7"));
        assert!(sibling.public_key.is_some());
        assert!(sibling.ca_pem.is_some());

        // And the name knows who its co-edges are, with the secret to
        // reach them.
        assert_eq!(
            crate::infra::repositories::edges::peers_for(&database, "app.example.com")
                .await
                .expect("query"),
            vec!["nd-sibling".to_string()]
        );
        assert_eq!(
            crate::infra::repositories::edges::secret_for(&database, "app.example.com")
                .await
                .expect("query")
                .as_deref(),
            Some("the-shared-secret")
        );
    }

    /// claim rule finally does its job: two nodes pointing one hostname
    /// at different backends is not a conflict anything can resolve,
    /// A bucket's name served for the node that owns its store reads the
    /// signature as the owner's edge does, and takes the store's name off
    /// the air like any other when it is withdrawn.
    #[tokio::test]
    async fn a_store_name_served_for_another_node_keeps_its_public_half_until_withdrawn() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let edge = |upstreams: Vec<String>| errand::Edge {
            hostname: "uploads.files.example".into(),
            upstreams,
            peers: Vec::new(),
            secret: None,
            redirect_to: None,
            allowed: None,
            s3_public: Some(vec!["10.42.0.3:30002".into()]),
        };
        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-owner",
            edge(vec!["10.42.0.3:30001".into()]),
        )
        .await
        .expect("served");
        let routes = crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes");
        assert!(routes.contains(&(
            "uploads.files.example".into(),
            crate::infra::edge::routes::Upstream::S3 {
                api: vec!["10.42.0.3:30001".parse().expect("an address")],
                public: vec!["10.42.0.3:30002".parse().expect("an address")],
            }
        )));

        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-owner",
            edge(Vec::new()),
        )
        .await
        .expect("withdrawn");
        assert!(!crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes")
            .iter()
            .any(|(host, _)| host == "uploads.files.example"));
    }

    /// A name sent as a redirect is answered with one, and a withdrawal
    /// takes it away like any name held for another node.
    #[tokio::test]
    async fn a_name_sent_as_a_redirect_redirects_here_until_it_is_withdrawn() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let edge = |upstreams: Vec<String>| errand::Edge {
            hostname: "www.teresaasprilla.com".into(),
            upstreams,
            peers: Vec::new(),
            secret: None,
            redirect_to: Some("teresaasprilla.com".into()),
            allowed: None,
            s3_public: None,
        };
        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-owner",
            edge(vec!["10.42.0.3:30000".into()]),
        )
        .await
        .expect("served");
        let routes = crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes");
        assert!(routes.contains(&(
            "www.teresaasprilla.com".into(),
            crate::infra::edge::routes::Upstream::Redirect("teresaasprilla.com".into())
        )));
        assert!(crate::infra::network::claimed_for_others(&database)
            .await
            .expect("claims")
            .contains(&"www.teresaasprilla.com".to_string()));

        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-owner",
            edge(Vec::new()),
        )
        .await
        .expect("withdrawn");
        assert!(!crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes")
            .iter()
            .any(|(host, _)| host == "www.teresaasprilla.com"));
        assert!(crate::infra::network::claimed_for_others(&database)
            .await
            .expect("claims")
            .is_empty());
    }

    /// A name served for another node keeps the list that node sent, an
    /// empty one closes it, and an owner that sent none — one older than
    /// allowlists — has its name served as it was.
    #[tokio::test]
    async fn a_name_served_for_another_node_keeps_the_list_it_came_with() {
        use crate::infra::edge::routes::Allowed;
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let edge = |hostname: &str, allowed: Option<Vec<String>>| errand::Edge {
            hostname: hostname.into(),
            upstreams: vec!["10.42.0.3:30000".into()],
            peers: Vec::new(),
            secret: None,
            redirect_to: None,
            allowed,
            s3_public: None,
        };
        for told in [
            edge("office.example", Some(vec!["203.0.113.5".into()])),
            edge("shut.example", Some(Vec::new())),
            edge("old.example", None),
        ] {
            serve_name(
                &database,
                &Config::default(),
                &Container::new(),
                "nd-owner",
                told,
            )
            .await
            .expect("served");
        }

        let loaded = crate::infra::edge::routes::load(&database)
            .await
            .expect("load");
        let allowed = |host: &str| {
            loaded
                .routes
                .iter()
                .find(|(name, _, _)| name == host)
                .map(|(_, _, allowed)| allowed.clone())
                .expect("served")
        };
        assert_eq!(
            allowed("office.example"),
            Allowed::Only(vec!["203.0.113.5/32".parse().expect("a range")])
        );
        assert_eq!(allowed("shut.example"), Allowed::Only(Vec::new()));
        assert_eq!(allowed("old.example"), Allowed::Unsaid);
    }

    /// and choosing silently would make the wrong backend look right.
    #[tokio::test]
    async fn a_name_is_served_for_one_authority_and_the_second_is_told_who_has_it() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let edge = errand::Edge {
            hostname: "app.example.com".into(),
            upstreams: vec!["10.42.0.3:30000".into(), "10.42.0.3:30001".into()],
            peers: Vec::new(),
            secret: None,
            redirect_to: None,
            allowed: None,
            s3_public: None,
        };

        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-first",
            edge.clone(),
        )
        .await
        .expect("served");

        // The route is there, with one upstream per replica.
        let routes = crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes");
        let (_, upstream) = routes
            .iter()
            .find(|(host, _)| host == "app.example.com")
            .expect("a route");
        assert_eq!(
            *upstream,
            crate::infra::edge::routes::Upstream::Proxy(vec![
                "10.42.0.3:30000".parse().unwrap(),
                "10.42.0.3:30001".parse().unwrap(),
            ])
        );

        // Sent twice by the same authority is the same instruction.
        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-first",
            edge.clone(),
        )
        .await
        .expect("again");

        let refused = serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-second",
            edge,
        )
        .await
        .expect_err("refused");
        assert!(
            refused.contains("nd-first"),
            "and names who has it: {refused}"
        );
    }

    /// A route this node keeps for somebody else must survive its own
    /// deployments. It has no local service behind it, and that absence
    /// is what the local sync uses to leave it alone — without it, the
    /// name went off the air every time anything deployed here.
    #[tokio::test]
    async fn an_edge_route_survives_a_local_sync() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        serve_name(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-first",
            errand::Edge {
                hostname: "app.example.com".into(),
                upstreams: vec!["10.42.0.3:30000".into()],
                peers: Vec::new(),
                secret: None,
                redirect_to: None,
                allowed: None,
                s3_public: None,
            },
        )
        .await
        .expect("served");

        // What a local deployment does at the end of every sync.
        crate::infra::edge::routes::retain_proxies(&database, &[])
            .await
            .expect("retain");

        let routes = crate::infra::edge::routes::load_all(&database)
            .await
            .expect("routes");
        assert!(
            routes.iter().any(|(host, _)| host == "app.example.com"),
            "a local deploy took somebody else's name off the air"
        );
    }

    /// The instruction a node must refuse rather than obey.
    ///
    /// Two primaries is two databases taking writes under one name, and
    /// nothing downstream could reconcile them — not the replication
    /// slot, not the reader, not the operator. Holding the primary is an
    /// ordinary request now; holding it while being told to follow
    /// somebody describes a second one.
    #[tokio::test]
    async fn an_errand_that_asks_for_a_second_primary_is_refused() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Store],
        )
        .await
        .expect("grant");

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Database,
                payload: serde_json::json!({
                    "project": "shared", "service": "orders",
                    "image": "docker.io/library/postgres:17-alpine",
                    "registry": "docker.io",
                    "memory_limit": 268435456u64,
                    "engine": "postgres", "version": "17",
                    "database_name": "orders", "admin_user": "orders",
                    "admin_password": "a", "replication_user": "r",
                    "replication_password": "b",
                    "primary": "10.42.0.1:30002",
                    "slots": [1, 2],
                    "primary_slot": 1,
                }),
            },
        )
        .await
        .expect_err("refused");

        assert!(error.contains("a primary follows nobody"), "{error}");
        assert!(
            services::all(&database, None)
                .await
                .expect("services")
                .is_empty(),
            "it was refused before anything was written"
        );
    }

    /// The other half of the same mistake: a read-only copy with nothing
    /// to follow comes up as a primary of its own.
    #[tokio::test]
    async fn a_standby_sent_with_no_primary_is_refused() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Store],
        )
        .await
        .expect("grant");

        let error = carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Database,
                payload: database_errand("postgres", "17", &[2], "", &[]),
            },
        )
        .await
        .expect_err("refused");

        assert!(error.contains("no primary to follow"), "{error}");
        assert!(services::all(&database, None)
            .await
            .expect("services")
            .is_empty());
    }

    /// A primary placed here by its owner, for either engine: the rows the
    /// deploy path reads to initialise one rather than to follow one.
    ///
    /// The receiving node refused the primary's slot until 0.34.0, so a
    /// primary moved off its node was stopped where it ran and started
    /// nowhere — `nubo-testing-db` on node-0, "Waiting for that node" for
    /// ever.
    #[tokio::test]
    async fn an_errand_for_the_primary_makes_a_database_that_follows_nobody() {
        for (engine, version, port, mount) in [
            (
                "postgres",
                "17",
                crate::domain::policies::postgres::PORT,
                crate::domain::policies::postgres::DATA_MOUNT,
            ),
            (
                "mysql",
                "8.4",
                crate::domain::policies::mysql::PORT,
                crate::domain::policies::mysql::DATA_MOUNT,
            ),
        ] {
            let database = crate::infra::db::open_in_memory().await.expect("open");
            crate::infra::network::capability::grant(
                &database,
                "nd-a",
                &[crate::domain::values::capability::Capability::Store],
            )
            .await
            .expect("grant");

            carry_out(
                &database,
                &Config::default(),
                &Container::new(),
                "nd-a",
                Errand {
                    id: "er-1".into(),
                    kind: Kind::Database,
                    payload: database_errand(engine, version, &[1], "", &["10.42.0.1/32"]),
                },
            )
            .await
            .unwrap_or_else(|error| panic!("{engine}: {error}"));

            let service = services::all(&database, None)
                .await
                .expect("services")
                .pop()
                .expect("one");
            assert_eq!(service.kind.engine().map(|e| e.as_str()), Some(engine));
            let row = crate::infra::repositories::databases::of_service(&database, &service.id)
                .await
                .expect("query")
                .expect("an engine row");
            assert_eq!(row.primary_endpoint, None, "{engine}");
            assert_eq!(
                row.role_of(1),
                crate::domain::policies::postgres::Role::Primary
            );
            assert_eq!(
                row.replication_from,
                Some(vec!["10.42.0.1/32".to_string()]),
                "{engine}"
            );
            assert_eq!(
                ports::of_service(&database, &service.id)
                    .await
                    .expect("ports")
                    .first()
                    .map(|declared| declared.container_port),
                Some(port),
                "{engine}"
            );
            assert_eq!(
                crate::infra::repositories::volumes::of_service(&database, &service.id)
                    .await
                    .expect("volumes")
                    .first()
                    .map(|volume| volume.path.clone()),
                Some(mount.to_string()),
                "{engine}"
            );
            assert_eq!(
                replicas::of_service(&database, &service.id)
                    .await
                    .expect("replicas")
                    .iter()
                    .map(|replica| replica.slot)
                    .collect::<Vec<_>>(),
                vec![1]
            );
        }
    }

    fn database_errand(
        engine: &str,
        version: &str,
        slots: &[u32],
        primary: &str,
        replication_from: &[&str],
    ) -> serde_json::Value {
        serde_json::json!({
            "project": "shared", "service": "orders",
            "image": format!("docker.io/library/{engine}:{version}"),
            "registry": "docker.io",
            "memory_limit": 268435456u64,
            "engine": engine, "version": version,
            "database_name": "orders", "admin_user": "orders",
            "admin_password": "a", "replication_user": "r",
            "replication_password": "b",
            "primary": primary,
            "slots": slots,
            "primary_slot": 1,
            "replication_from": replication_from,
            "running": false,
        })
    }

    /// What the owner decides about a database travels with it: the name
    /// somebody chose there, that it is published there, and the
    /// certificate its page shows — kept here under that name, presented as
    /// it came, and taken only from the node that placed the database.
    #[tokio::test]
    async fn a_primary_held_here_answers_to_the_owners_name_with_the_owners_certificate() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        for node in ["nd-a", "nd-b"] {
            crate::infra::network::capability::grant(
                &database,
                node,
                &[crate::domain::values::capability::Capability::Store],
            )
            .await
            .expect("grant");
        }
        let mut payload = database_errand("postgres", "17", &[1], "", &[]);
        payload["name"] = serde_json::json!("db.shop.example");
        payload["published"] = serde_json::json!(true);
        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Database,
                payload,
            },
        )
        .await
        .expect("held");

        let service = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("one");
        let row = crate::infra::repositories::databases::of_service(&database, &service.id)
            .await
            .expect("query")
            .expect("an engine row");
        assert_eq!(row.owner_name.as_deref(), Some("db.shop.example"));
        assert!(
            row.owner_published,
            "so pg_hba admits clients from outside the project"
        );
        let project = crate::infra::repositories::projects::all(&database)
            .await
            .expect("projects")
            .pop()
            .expect("one");
        let names = crate::infra::deploy::certificate_names(&database, &project, &service).await;
        assert_eq!(names.first().map(String::as_str), Some("db.shop.example"));
        assert!(
            names.contains(&"db-ro.shop.example".to_string()),
            "{names:?}"
        );

        let owner = crate::infra::db::open_in_memory().await.expect("open");
        let signed = crate::infra::edge::certs::ensure_self_signed(&owner, &names[0], &names)
            .await
            .expect("signed by the owner");
        let certificate = serde_json::json!({
            "name": "db.shop.example",
            "cert_pem": signed.cert_pem,
            "key_pem": signed.key_pem,
            "database": true,
        });

        let refused = carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-b",
            Errand {
                id: "er-2".into(),
                kind: Kind::Certificate,
                payload: certificate.clone(),
            },
        )
        .await
        .expect_err("not the node that placed it");
        assert!(refused.contains("holds no database called"), "{refused}");

        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            Errand {
                id: "er-3".into(),
                kind: Kind::Certificate,
                payload: certificate,
            },
        )
        .await
        .expect("kept");
        let presented = crate::infra::deploy::database_certificate(&database, &names)
            .await
            .expect("a certificate");
        assert_eq!(
            presented.cert_pem, signed.cert_pem,
            "presented as it came, not reissued by this node's authority"
        );
        assert_eq!(
            presented.source,
            crate::infra::edge::certs::Source::Received
        );
    }

    /// MySQL has no read-only copies yet, so a node that sends a copy of
    /// one is a mistake on the sending side: it would be deployed here as
    /// a standby this node cannot make. Its primary is another matter —
    /// see the test above.
    #[tokio::test]
    async fn an_errand_for_a_copy_of_a_mysql_database_is_refused() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Store],
        )
        .await
        .expect("grant");

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Database,
                payload: serde_json::json!({
                    "project": "shared", "service": "orders",
                    "image": "docker.io/library/mysql:8.4",
                    "registry": "docker.io",
                    "memory_limit": 268435456u64,
                    "engine": "mysql", "version": "8.4",
                    "database_name": "orders", "admin_user": "orders",
                    "admin_password": "a", "replication_user": "r",
                    "replication_password": "b",
                    "primary": "10.42.0.1:30002",
                    "slots": [2],
                    "primary_slot": 1,
                }),
            },
        )
        .await
        .expect_err("refused");

        assert!(
            error.contains("MySQL database has no read-only copies"),
            "{error}"
        );
        assert!(services::all(&database, None)
            .await
            .expect("services")
            .is_empty());
    }

    /// Keeping somebody's data is a different favour from running
    /// somebody's container, so `host` does not buy it.
    #[tokio::test]
    async fn a_node_that_only_agreed_to_host_will_not_hold_a_database() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-a",
            Errand {
                id: "er-1".into(),
                kind: Kind::Database,
                payload: serde_json::json!({}),
            },
        )
        .await
        .expect_err("refused");
        assert!(error.contains("has not agreed to `store`"), "{error}");
    }

    fn store_errand(
        slots: &[u32],
        running: bool,
        buckets: &[&str],
        keys: &[(&str, &str)],
    ) -> Errand {
        Errand {
            id: format!("er-{}", wabot::prelude::password::generate(8)),
            kind: Kind::Store,
            payload: serde_json::json!({
                "project": "shared", "service": "files",
                "image": crate::domain::policies::garage::image_for("2").expect("image"),
                "version": "2",
                "memory_limit": 268435456u64,
                "disk_limit": 10737418240u64,
                "rpc_secret": "ab".repeat(32),
                "admin_token": "token",
                "slots": slots,
                "running": running,
                "buckets": buckets.iter().map(|name| serde_json::json!({
                    "name": name, "max_size": 1048576u64,
                })).collect::<Vec<_>>(),
                "keys": keys.iter().map(|(bucket, id)| serde_json::json!({
                    "bucket": bucket, "name": "web", "access_key_id": id,
                    "secret_key": "s".repeat(64), "access": "read_only",
                })).collect::<Vec<_>>(),
            }),
        }
    }

    async fn keeping_stores_for(database: &SqliteDatabase, authority: &str) {
        crate::infra::network::capability::grant(
            database,
            authority,
            &[crate::domain::values::capability::Capability::Store],
        )
        .await
        .expect("grant");
    }

    /// A store kept for another node is the owner's rows, landed: Garage's
    /// two ports, its volume, and the buckets and keys the owner wrote —
    /// and a second errand that no longer names a bucket takes it away.
    #[tokio::test]
    async fn a_store_errand_keeps_what_the_owner_wrote_and_nothing_it_removed() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        keeping_stores_for(&database, "nd-a").await;
        let (config, container) = (Config::default(), Container::new());
        carry_out(
            &database,
            &config,
            &container,
            "nd-a",
            store_errand(&[1], false, &["logs", "uploads"], &[("uploads", "GK1")]),
        )
        .await
        .expect("kept");

        let service = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("one");
        assert_eq!(service.kind, crate::domain::entities::service::Kind::Garage);
        assert_eq!(service.origin_node_id.as_deref(), Some("nd-a"));
        let mut declared: Vec<u16> = ports::of_service(&database, &service.id)
            .await
            .expect("ports")
            .iter()
            .map(|port| port.container_port)
            .collect();
        declared.sort();
        assert_eq!(declared, vec![3900, 3902]);
        assert_eq!(
            crate::infra::repositories::volumes::of_service(&database, &service.id)
                .await
                .expect("volumes")
                .len(),
            1
        );
        let names = |database: SqliteDatabase, id: String| async move {
            let mut names: Vec<String> =
                crate::infra::repositories::object_stores::buckets(&database, &id)
                    .await
                    .expect("buckets")
                    .into_iter()
                    .map(|bucket| bucket.name.as_str().to_string())
                    .collect();
            names.sort();
            names
        };
        assert_eq!(
            names(database.clone(), service.id.clone()).await,
            vec!["logs", "uploads"]
        );

        carry_out(
            &database,
            &config,
            &container,
            "nd-a",
            store_errand(&[1], false, &["uploads"], &[]),
        )
        .await
        .expect("kept again");
        assert_eq!(
            names(database.clone(), service.id.clone()).await,
            vec!["uploads"]
        );
        assert!(
            crate::infra::repositories::object_stores::keys_of_store(&database, &service.id)
                .await
                .expect("keys")
                .is_empty()
        );
        assert_eq!(services::all(&database, None).await.expect("all").len(), 1);
    }

    /// The switch is this machine's operator's, and the owner learns about
    /// it from the copy's row, which travels home on the next report —
    /// an errand's own outcome reaches only the owner's journal.
    #[tokio::test]
    async fn a_node_with_stores_turned_off_says_so_on_the_copy_it_was_asked_to_keep() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        keeping_stores_for(&database, "nd-a").await;
        let refused = carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            store_errand(&[1], true, &[], &[]),
        )
        .await
        .expect_err("off");
        assert_eq!(refused, crate::domain::policies::garage::OFF);
        let service = services::all(&database, None)
            .await
            .expect("services")
            .pop()
            .expect("one");
        let copies = replicas::of_service(&database, &service.id)
            .await
            .expect("replicas");
        assert_eq!(
            copies[0].last_error.as_deref(),
            Some(crate::domain::policies::garage::OFF)
        );
    }

    #[tokio::test]
    async fn a_node_that_only_agreed_to_host_will_not_keep_a_store() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::capability::grant(
            &database,
            "nd-a",
            &[crate::domain::values::capability::Capability::Host],
        )
        .await
        .expect("grant");
        let refused = carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            store_errand(&[1], false, &[], &[]),
        )
        .await
        .expect_err("refused");
        assert!(refused.contains("has not agreed to `store`"), "{refused}");
        assert!(services::all(&database, None)
            .await
            .expect("all")
            .is_empty());
    }

    /// A payload that will not parse is a refusal with a reason too,
    /// and not a panic on the node that received it.
    #[tokio::test]
    async fn a_host_errand_that_makes_no_sense_is_refused() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        crate::infra::network::capability::grant(
            &database,
            "nd-authority",
            &crate::domain::values::capability::Capability::ALL,
        )
        .await
        .expect("grant");

        let error = carry_out(
            &database,
            &Config::default(),
            &container,
            "nd-authority",
            Errand {
                id: "er-1".into(),
                kind: Kind::Host,
                payload: serde_json::json!({ "project": "only-this" }),
            },
        )
        .await
        .expect_err("refused");

        assert!(error.contains("not a host errand"), "{error}");
    }

    /// Two organisations sending one project name are refused, never
    /// merged.
    ///
    /// **Merging is the outcome that loses work**: two unrelated
    /// customers' services under one project, each able to see and stop
    /// the other's, with nothing on any page saying it had happened. A
    /// refusal naming who holds the name is a thing somebody acts on.
    ///
    /// The limit it leaves is real and written down where the code is:
    /// the second organisation cannot land a project called `orders`
    /// here at all. Lifting that means the slug becoming unique per
    /// organisation rather than per node, and the slug is what every URL
    /// addresses a project by.
    #[tokio::test]
    async fn two_authorities_cannot_land_one_project_name() {
        let database = crate::infra::db::open_in_memory().await.expect("open");

        let first = ensure_project(&database, "orders", "nd-acme000001")
            .await
            .expect("the first lands");
        assert_eq!(first.origin_node_id.as_deref(), Some("nd-acme000001"));

        let refused = ensure_project(&database, "orders", "nd-globex0001")
            .await
            .expect_err("the second is refused");
        assert!(refused.contains("nd-acme000001"), "{refused}");

        // And nothing was taken from the first.
        assert_eq!(
            crate::infra::repositories::projects::all(&database)
                .await
                .expect("projects")
                .len(),
            1,
            "a second project appeared, or the first was rewritten"
        );
        assert_eq!(
            crate::infra::repositories::projects::find(&database, &first.id)
                .await
                .expect("query")
                .expect("row")
                .origin_node_id
                .as_deref(),
            Some("nd-acme000001"),
        );
    }

    /// And this node's own project is never adopted by an errand.
    #[tokio::test]
    async fn an_errand_does_not_take_over_this_nodes_own_project() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let mine = crate::infra::repositories::projects::create(&database, "orders")
            .await
            .expect("this node's own");

        let refused = ensure_project(&database, "orders", "nd-somebody01")
            .await
            .expect_err("refused");
        assert!(refused.contains("of its own"), "{refused}");
        assert!(
            crate::infra::repositories::projects::find(&database, &mine.id)
                .await
                .expect("query")
                .expect("row")
                .is_ours(),
            "somebody else's errand took this node's project"
        );
    }

    /// A withdrawal is never refused for want of room.
    ///
    /// **The check at the door refuses taking work on, never putting it
    /// down.** An errand with no slots means "take this off that
    /// machine" and one that says stop means stop; both have to be
    /// obeyed whatever the numbers say, or a node that filled up has no
    /// way out and the owner doing the right thing is the one refused.
    ///
    /// It is the shape the edge revocation already taught, one resource
    /// along: the grant was asked for before the errand was read, so
    /// revoking it blocked the empty-upstream errand that exists to clean
    /// up. Consent is for taking work on; so is room.
    ///
    /// **The refusing half cannot be asserted here**, and the reason is
    /// worth knowing before somebody tries: the door asks this machine's
    /// own meters, `node::memory::read` reads `/proc/meminfo`, and on the
    /// laptop the suite runs on there is none — so `known` is false and
    /// nothing is enforced, which is the documented behaviour and not a
    /// gap. The arithmetic is pinned by `Rooms::admits` where it is pure,
    /// and that it refuses at all is a node run.
    #[tokio::test]
    async fn a_withdrawal_is_never_refused_for_want_of_room() {
        let database = std::sync::Arc::new(crate::infra::db::open_in_memory().await.expect("open"));
        let config = Config::default();
        let container = Container::new();
        // With a deployer, or the check is skipped for want of meters and
        // this test would pass against no check at all.
        container.register_instance::<crate::infra::deploy::Deployer>(std::sync::Arc::new(
            crate::infra::deploy::Deployer::new(database.clone(), &config),
        ));
        let database = &*database;

        // Nothing this node can promise, so anything that asks for room
        // is refused. A reserve larger than the machine is the smallest
        // way to say "full" without needing a machine of a particular
        // size.
        crate::infra::node::settings::set_memory_reserve(database, Some(u64::MAX))
            .await
            .expect("reserve");

        let errand = |slots: Vec<u32>, running: bool| errand::Host {
            project: "shared".into(),
            service: "web".into(),
            image: "hub.example.com/proj/app@sha256:aaa".into(),
            registry: "hub.example.com".into(),
            username: None,
            secret: None,
            env: Default::default(),
            port: None,
            ports: Vec::new(),
            volumes: Vec::new(),
            slots,
            running,
            memory_limit: Some(512 * 1024 * 1024),
            cpu_millicores: None,
            disk_limit: None,
            entrypoint: None,
            command: None,
        };

        // Both spellings of putting it down: hold none of it, and stop
        // what you hold.
        //
        // Asserted on the *reason* rather than on success, because there
        // is no containerd here and stopping a container reaches for one.
        // What this pins is that room is never why — a withdrawal that
        // failed for want of space is the hole this guards.
        for instruction in [errand(Vec::new(), true), errand(vec![1], false)] {
            if let Err(error) =
                host_service(database, &config, &container, "nd-authority", instruction).await
            {
                assert!(
                    !error.contains("does not fit"),
                    "a full node refused to be emptied: {error}"
                );
            }
        }
    }

    /// A copy placed here runs under the ceilings it was placed with.
    ///
    /// **They did not travel at all.** `errand::Host` carried the image,
    /// the environment, the port and the slots, and neither ceiling — so
    /// a copy on somebody else's machine ran with no `memory.max` and no
    /// `cpu.max`, free to take that machine. Worse quietly: that node's
    /// `committed` sums the ceilings on the rows it holds, so the copy
    /// did not count against what it had left to promise, and the node
    /// had no idea it had promised anything.
    ///
    /// The second half is the one that would have been left out. An
    /// absent ceiling is a real instruction — the owner cleared it — and
    /// a receiver that only ever wrote `Some` would hold the old number
    /// for ever, refusing work on the strength of a reservation nobody
    /// still wanted.
    #[tokio::test]
    async fn a_copy_runs_under_the_ceilings_it_was_placed_with() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let container = Container::new();

        // `running: false` so this ends at the intent rather than at a
        // deployment: there is no containerd here, and what is being
        // pinned is the rows the instruction writes on the way past.
        let errand = |memory, cpu| errand::Host {
            project: "shared".into(),
            service: "web".into(),
            image: "hub.example.com/proj/app@sha256:aaa".into(),
            registry: "hub.example.com".into(),
            username: None,
            secret: None,
            env: Default::default(),
            port: None,
            ports: Vec::new(),
            volumes: Vec::new(),
            slots: vec![1],
            running: false,
            memory_limit: memory,
            cpu_millicores: cpu,
            disk_limit: None,
            entrypoint: None,
            command: None,
        };

        let ceilings = || async {
            let project = crate::infra::repositories::projects::all(&database)
                .await
                .expect("projects")
                .into_iter()
                .find(|project| project.slug == "shared")
                .expect("the project the errand made");
            let service = services::in_project(&database, &project.id, "web")
                .await
                .expect("services")
                .expect("the service the errand made");
            (service.memory_limit, service.cpu_millicores)
        };

        host_service(
            &database,
            &config,
            &container,
            "nd-authority",
            errand(Some(256 * 1024 * 1024), Some(500)),
        )
        .await
        .expect("carried out");
        assert_eq!(ceilings().await, (Some(256 * 1024 * 1024), Some(500)));

        // And the owner clearing them reaches here too, rather than the
        // copy keeping a reservation nobody asked for any more.
        host_service(
            &database,
            &config,
            &container,
            "nd-authority",
            errand(None, None),
        )
        .await
        .expect("carried out again");
        assert_eq!(
            ceilings().await,
            (None, None),
            "an absent ceiling is an instruction, not a gap"
        );
    }

    #[tokio::test]
    async fn a_copy_runs_the_command_its_owner_chose_and_the_image_once_it_is_cleared() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let container = Container::new();
        let words = |line: &[&str]| Some(line.iter().map(|word| word.to_string()).collect());

        let errand = |entrypoint: Option<Vec<String>>, command: Option<Vec<String>>| errand::Host {
            project: "shared".into(),
            service: "web".into(),
            image: "hub.example.com/proj/app@sha256:aaa".into(),
            registry: "hub.example.com".into(),
            username: None,
            secret: None,
            env: Default::default(),
            port: None,
            ports: Vec::new(),
            volumes: Vec::new(),
            slots: vec![1],
            running: false,
            memory_limit: None,
            cpu_millicores: None,
            disk_limit: None,
            entrypoint,
            command,
        };
        let process = || async {
            let project = crate::infra::repositories::projects::all(&database)
                .await
                .expect("projects")
                .into_iter()
                .find(|project| project.slug == "shared")
                .expect("the project the errand made");
            let service = services::in_project(&database, &project.id, "web")
                .await
                .expect("services")
                .expect("the service the errand made");
            let words = |line: Option<crate::domain::values::command_line::CommandLine>| {
                line.map(|line| line.words().to_vec())
            };
            (words(service.entrypoint), words(service.command))
        };

        host_service(
            &database,
            &config,
            &container,
            "nd-authority",
            errand(words(&["/app/migrate"]), words(&["--to", "latest"])),
        )
        .await
        .expect("carried out");
        assert_eq!(
            process().await,
            (words(&["/app/migrate"]), words(&["--to", "latest"]))
        );

        host_service(
            &database,
            &config,
            &container,
            "nd-authority",
            errand(None, None),
        )
        .await
        .expect("carried out again");
        assert_eq!(
            process().await,
            (None, None),
            "the owner cleared it, and the copy here would go on running the old one"
        );

        let refused = host_service(
            &database,
            &config,
            &container,
            "nd-authority",
            errand(None, words(&["", "server.js"])),
        )
        .await
        .expect_err("a command with no program");
        assert!(refused.contains("program"), "{refused}");
    }

    /// An authority with no public certificate signs its registry's with
    /// its own CA, and a copy placed here pulled from it as from an
    /// unknown issuer until containerd was given that CA — on the VM
    /// nodes, 2026-11-20. The errand that brings the credential brings the
    /// trust, and an authority that has no CA any more leaves none behind.
    #[tokio::test]
    async fn the_authoritys_registry_is_trusted_by_the_ca_kept_at_the_join() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let data = tempfile::tempdir().expect("tempdir");
        let mut config = Config::default();
        config.node.data_dir = data.path().to_path_buf();
        let authority = |ca_pem: Option<&str>| super::super::Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: "nd-authority".into(),
            name: "hub.example.com".into(),
            kind: super::super::Kind::Public,
            endpoint: Some("hub.example.com:443".into()),
            public_key: None,
            overlay_ip: Some("10.42.0.1".into()),
            is_self: false,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: ca_pem.map(str::to_string),
        };
        let errand = || errand::Host {
            project: "shared".into(),
            service: "web".into(),
            image: "hub.example.com/proj/app@sha256:aaa".into(),
            registry: "hub.example.com".into(),
            username: Some("wabot".into()),
            secret: Some("a-push-token".into()),
            env: Default::default(),
            port: None,
            ports: Vec::new(),
            volumes: Vec::new(),
            slots: vec![1],
            running: false,
            memory_limit: None,
            cpu_millicores: None,
            disk_limit: None,
            entrypoint: None,
            command: None,
        };
        let file = crate::infra::runtime::images::hosts_dir(data.path())
            .join("hub.example.com")
            .join("ca.crt");

        super::super::save(&database, &authority(Some("THE AUTHORITY'S CA")))
            .await
            .expect("the authority");
        host_service(
            &database,
            &config,
            &Container::new(),
            "nd-authority",
            errand(),
        )
        .await
        .expect("carried out");
        assert_eq!(
            std::fs::read_to_string(&file).expect("trusted"),
            "THE AUTHORITY'S CA"
        );

        super::super::save(&database, &authority(None))
            .await
            .expect("the authority");
        host_service(
            &database,
            &config,
            &Container::new(),
            "nd-authority",
            errand(),
        )
        .await
        .expect("carried out");
        assert!(
            !file.exists(),
            "a CA nobody holds any more is still trusted"
        );
    }

    /// The same errand twice points one service at the image rather
    /// than making a second beside it — which is what a re-handed
    /// errand has to mean, since the far end hands one over again
    /// whenever the answer did not get back.
    #[tokio::test]
    async fn the_same_errand_twice_converges_on_one_service() {
        let database = crate::infra::db::open_in_memory().await.expect("open");

        for image in [
            "hub.example.com/proj/app@sha256:aaa",
            "hub.example.com/proj/app@sha256:bbb",
        ] {
            let host = errand::Host {
                project: "shared".into(),
                service: "web".into(),
                image: image.into(),
                registry: "hub.example.com".into(),
                username: Some("wabot".into()),
                secret: Some("a-push-token".into()),
                env: Default::default(),
                port: None,
                ports: Vec::new(),
                volumes: Vec::new(),
                slots: vec![1],
                running: true,
                memory_limit: None,
                cpu_millicores: None,
                disk_limit: None,
                entrypoint: None,
                command: None,
            };
            // The rows, without the queue — `run_command` wants a
            // container this test has no reason to build, and what is
            // being pinned here is convergence of the rows.
            let project = ensure_project(&database, &host.project, "nd-authority")
                .await
                .expect("project");
            let existing = services::in_project(
                &database,
                &project.id,
                crate::domain::values::slug::Slug::of(&host.service).as_str(),
            )
            .await
            .expect("services");
            match existing {
                Some(service) => services::set_image(&database, &service.id, &host.image)
                    .await
                    .expect("set image"),
                None => {
                    crate::infra::repositories::services::create(
                        &database,
                        &project.id,
                        &host.service,
                        &host.image,
                        &[],
                    )
                    .await
                    .expect("create");
                }
            }
        }

        let projects = crate::infra::repositories::projects::all(&database)
            .await
            .expect("projects");
        assert_eq!(projects.len(), 1, "a second project was made");
        let service = services::in_project(&database, &projects[0].id, "web")
            .await
            .expect("services")
            .expect("one service");
        assert_eq!(service.image, "hub.example.com/proj/app@sha256:bbb");
    }

    /// What lands on this node from an errand is derived, and has to
    /// read that way from the moment it exists: a service that was ours
    /// for even a moment is one this console would have offered to
    /// edit.
    #[tokio::test]
    async fn what_arrives_on_an_errand_belongs_to_the_node_that_sent_it() {
        let database = crate::infra::db::open_in_memory().await.expect("open");

        let project = ensure_project(&database, "shared", "nd-authority")
            .await
            .expect("project");
        assert!(!project.is_ours());
        assert_eq!(project.origin_node_id.as_deref(), Some("nd-authority"));

        let made = crate::infra::repositories::services::create(
            &database,
            &project.id,
            "web",
            "hub.example/p/a:1",
            &[],
        )
        .await
        .expect("service");
        services::set_origin(&database, &made.id, "nd-authority")
            .await
            .expect("origin");

        let stored = services::in_project(&database, &project.id, "web")
            .await
            .expect("query")
            .expect("there");
        assert!(!stored.is_ours());
        assert_eq!(stored.origin_node_id.as_deref(), Some("nd-authority"));
    }

    /// A project this node made itself is not an errand's to use, even
    /// when the names match. Adopting it would take somebody's own work
    /// away from them and mark it foreign, which is the kind of thing
    /// nobody would go looking for afterwards.
    #[tokio::test]
    async fn an_errand_does_not_take_over_a_project_this_node_made() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let mine = crate::infra::repositories::projects::create(&database, "shared")
            .await
            .expect("mine");

        let error = ensure_project(&database, "shared", "nd-authority")
            .await
            .expect_err("refused");
        assert!(error.contains("of its own"), "{error}");

        let untouched = crate::infra::repositories::projects::find(&database, &mine.id)
            .await
            .expect("query")
            .expect("still here");
        assert!(untouched.is_ours(), "somebody's own project was taken over");
    }

    /// And a project from *another* authority is not this one's either
    /// — two nodes pointing one name at different things is the same
    /// conflict the claim rule refuses, one level down.
    #[tokio::test]
    async fn an_errand_does_not_take_over_another_authoritys_project() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        ensure_project(&database, "shared", "nd-first")
            .await
            .expect("first");

        let error = ensure_project(&database, "shared", "nd-second")
            .await
            .expect_err("refused");
        assert!(error.contains("nd-first"), "and names who has it: {error}");
    }

    /// The credential has to be stored before the deploy runs, because
    /// the pull is the last thing to happen and the first to need it.
    #[tokio::test]
    async fn the_registry_credential_lands_before_anything_is_pulled() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        registry_credentials::set(
            &database,
            "hub.example.com",
            &Credential {
                username: "wabot".into(),
                secret: "a-push-token".into(),
                hosts_dir: None,
            },
        )
        .await
        .expect("set");

        assert_eq!(
            registry_credentials::for_reference(&database, "hub.example.com/proj/app@sha256:aaa")
                .await
                .map(|c| c.secret),
            Some("a-push-token".to_string())
        );
    }

    fn zone_errand(id: &str, withdrawn: bool) -> Errand {
        Errand {
            id: id.into(),
            kind: Kind::Zone,
            payload: serde_json::json!({
                "name": "teresaasprilla.com",
                "serial": 1792387798u32,
                "default_ttl": 300,
                "records": [{ "name": "@", "kind": "A", "value": "209.50.48.176", "ttl": 300 }],
                "name_servers": ["node-0.example.net", "node-1.example.net"],
                "withdrawn": withdrawn,
            }),
        }
    }

    async fn answering_dns(database: &SqliteDatabase, granted_to: &[&str]) {
        crate::infra::network::capability::set_provides(
            database,
            crate::domain::values::capability::Capability::Dns,
            true,
        )
        .await
        .expect("dns on");
        for node in granted_to {
            crate::infra::network::capability::grant(
                database,
                node,
                &[crate::domain::values::capability::Capability::Dns],
            )
            .await
            .expect("grant");
        }
    }

    /// The zone arrives whole and is answered with the name servers it came
    /// with — this node may never have heard of the other one.
    #[tokio::test]
    async fn a_zone_from_a_node_granted_dns_is_answered_here() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        answering_dns(&database, &["nd-a"]).await;

        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            zone_errand("er-1", false),
        )
        .await
        .expect("held");

        let served = crate::infra::dns::what_this_node_serves(&database)
            .await
            .expect("served");
        assert_eq!(served.len(), 1);
        assert_eq!(served[0].zone.authority_id.as_deref(), Some("nd-a"));
        assert_eq!(served[0].records.len(), 1);
        assert_eq!(
            served[0].name_servers,
            vec!["node-0.example.net", "node-1.example.net"]
        );
    }

    #[tokio::test]
    async fn a_zone_from_a_node_never_granted_dns_is_refused() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        answering_dns(&database, &[]).await;

        let refused = carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            zone_errand("er-1", false),
        )
        .await;
        assert!(
            refused.is_err(),
            "a node that was never asked answered for somebody's domain"
        );
        assert!(crate::infra::dns::what_this_node_serves(&database)
            .await
            .expect("served")
            .is_empty());
    }

    /// Revoking the grant takes the zone off the air before anything is
    /// sent: the next read of what this node serves asks the grant.
    #[tokio::test]
    async fn a_zone_is_not_answered_once_its_senders_grant_is_revoked() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        answering_dns(&database, &["nd-a"]).await;
        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            zone_errand("er-1", false),
        )
        .await
        .expect("held");

        crate::infra::network::capability::grant(&database, "nd-a", &[])
            .await
            .expect("revoke");
        assert!(crate::infra::dns::what_this_node_serves(&database)
            .await
            .expect("served")
            .is_empty());
        assert_eq!(
            crate::infra::dns::forget_ungranted(&database).await,
            vec!["teresaasprilla.com".to_string()]
        );
    }

    /// The same rule edges learned the hard way: a withdrawal needs no
    /// permission, or revoking a grant leaves the zone answered for ever.
    #[tokio::test]
    async fn a_zone_can_be_taken_back_from_a_node_that_revoked_the_grant() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        answering_dns(&database, &["nd-a"]).await;
        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            zone_errand("er-1", false),
        )
        .await
        .expect("held");

        crate::infra::network::capability::grant(&database, "nd-a", &[])
            .await
            .expect("revoke");
        carry_out(
            &database,
            &Config::default(),
            &Container::new(),
            "nd-a",
            zone_errand("er-2", true),
        )
        .await
        .expect("a withdrawal needs no permission");
        assert!(crate::infra::dns::what_this_node_serves(&database)
            .await
            .expect("served")
            .is_empty());
    }
}
