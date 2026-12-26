//! `wabot-deploy doctor` — what is set up, what is not.
//!
//! Read-only, and safe to run against a live node. The point is to
//! answer "why is this not working" without an operator having to
//! know where the database lives or how the ledger is spelled.

use std::path::Path;

use crate::infra::config::Config;
use crate::infra::ledger::{self, Status, Step};

/// For the one line that names a day. `doctor` is not translated — it
/// runs on a terminal and prints what somebody pastes into an issue — so
/// these are in English like the rest of it.
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

pub async fn run(config: Config, config_path: &Path) -> anyhow::Result<i32> {
    let mut problems = 0usize;

    println!("wabot-deploy {}", crate::infra::update::VERSION);
    println!();

    println!("configuration");
    println!(
        "  file      {}",
        describe(config_path.exists(), config_path)
    );
    println!(
        "  data      {}",
        describe(config.node.data_dir.exists(), &config.node.data_dir)
    );
    println!("  https     port {}", config.edge.https_port);
    println!("  http      port {}", config.edge.http_port);
    // Said because a value in the file that the node no longer reads is
    // a value somebody edits and waits for.
    if let Some(domain) = config.seeded_domain() {
        println!("  seed      node.domain = {domain:?} — read at the first start only;");
        println!("            the node page decides the domain now");
    }
    if config.seeded_acme_off() {
        println!("  seed      acme.disabled = true — read at the first start only;");
        println!("            the node page decides whether ACME is asked now");
    }

    println!();
    println!("database");
    let database_path = config.database_path();
    if !database_path.exists() {
        println!(
            "  {}  MISSING — run `wabot-deploy install`",
            database_path.display()
        );
        problems += 1;
        println!();
        problems += machine_and_runtime(&config);
        return finish(problems);
    }
    println!("  {}", database_path.display());

    // Read-only in spirit, but opening applies pending migrations —
    // which is the honest thing: a schema the daemon would upgrade on
    // start is not a difference worth reporting as a problem.
    let database = match crate::infra::db::open(&database_path).await {
        Ok(database) => database,
        Err(error) => {
            println!("  cannot open: {error}");
            return finish(problems + 1);
        }
    };

    match crate::infra::db::status(&database).await {
        Ok(migrations) => {
            let drifted: Vec<&str> = migrations
                .iter()
                .filter(|m| m.drifted)
                .map(|m| m.id.as_str())
                .collect();
            println!(
                "  schema    {} migration(s) applied",
                migrations.iter().filter(|m| m.applied).count()
            );
            if !drifted.is_empty() {
                println!(
                    "  DRIFT     {} — the SQL changed after it ran",
                    drifted.join(", ")
                );
                problems += 1;
            }
        }
        Err(error) => {
            println!("  schema    unreadable: {error}");
            problems += 1;
        }
    }

    problems += machine_and_runtime(&config);

    println!();
    println!("storage");
    match crate::infra::deploy::Deployer::claimed(&database).await {
        Some(claims) => {
            // What is on the disk, not how many containers were asked
            // about. The first version printed the container count under
            // the word `volumes`, so a node with two containers and no
            // storage at all reported `volumes 2` — a report that says
            // something untrue is worse than one that says nothing.
            let root = crate::infra::repositories::volumes::root(&config.node.data_dir);
            let stored = std::fs::read_dir(&root)
                .map(|entries| entries.flatten().filter(|e| e.path().is_dir()).count())
                .unwrap_or(0);
            println!("  volumes     {stored} in {}", root.display());
            // Listed, never removed. A directory whose rows are missing
            // for a reason nobody has understood yet is one somebody can
            // still recover from — the same rule reconciliation follows
            // about a container no row claims. Not counted as a problem
            // for the same reason: it is disk to reclaim, by hand, once
            // somebody has looked.
            // All four kinds, not only the data. A copy leaves its
            // configuration, its names and its log beside its volume,
            // and for a long time this looked for one of the four — so
            // the two nobody could see accumulated a file per container
            // that ever ran here, silently.
            for (kind, orphan) in
                crate::infra::deploy::Deployer::leftovers(&config.node.data_dir, &claims)
            {
                println!(
                    "  orphan      {} ({kind}, no replica claims it)",
                    orphan.display()
                );
            }
        }
        None => println!("  volumes     unreadable: could not read what this node claims"),
    }
    let disk = crate::infra::node::disk::filesystem(&config.node.data_dir);
    let free = format!(
        "{} free of {}",
        crate::infra::node::memory::human(disk.available),
        crate::infra::node::memory::human(disk.total)
    );
    match crate::domain::policies::disk::nearly_full(disk.total, disk.available) {
        true => {
            problems += 1;
            println!("  DISK        {free} — under a tenth left");
        }
        false => println!("  disk        {free}"),
    }
    problems += archives(&database, &config).await;

    println!();
    println!("service");
    let init = crate::infra::bootstrap::init::Init::detect();
    if crate::infra::bootstrap::service::supervised() {
        println!("  managed by  {}", init.name());
        println!(
            "  file        {}",
            crate::infra::bootstrap::service::unit_path().display()
        );
        println!(
            "  state       {}",
            if crate::infra::bootstrap::service::is_active() {
                "active"
            } else {
                "not running"
            }
        );
    } else {
        println!("  nothing supervises services here; the node has to be run in the foreground");
    }

    // The way back from an update, which exists and was written down
    // nowhere. Both halves are kept deliberately — the binary that was
    // replaced, and a copy of the database taken before anything could
    // migrate it — and an operator who needs them at two in the morning
    // was expected to know two paths nobody had told them. There is no
    // button for this on purpose: putting a schema back is not a file
    // operation, which is exactly why the second half is a copy.
    let previous = std::path::Path::new(crate::infra::bootstrap::service::BINARY_PATH)
        .with_extension("previous");
    if previous.exists() {
        println!("  the way back {}", previous.display());
    }
    let backups = config.node.data_dir.join("backups");
    if let Some((path, count)) = newest_backup(&backups) {
        println!(
            "  database copy {} ({count} kept in {})",
            path.display(),
            backups.display()
        );
    }

    // What this node does about being gone, and whether it worked.
    //
    // Here rather than only on the console's Backup tab: a scheduled
    // backup that has been refused for a week is invisible in a journal
    // nobody reads, and this report is what somebody pastes into an
    // issue. The failure counts as a problem, because a node whose
    // backups are not happening is a node one disk away from nothing.
    println!();
    println!("backups");
    let plan = crate::infra::backup::plan::plan(&database).await;
    match plan.cadence {
        crate::infra::backup::plan::Cadence::Off => {
            println!("  schedule     none — `wabot-deploy backup` is the only way one is taken")
        }
        crate::infra::backup::plan::Cadence::Daily => {
            println!("  schedule     every day at {:02}:00 UTC", plan.hour)
        }
        crate::infra::backup::plan::Cadence::Weekly => println!(
            "  schedule     every {} at {:02}:00 UTC",
            WEEKDAYS
                .get(usize::from(plan.weekday))
                .copied()
                .unwrap_or("Sunday"),
            plan.hour
        ),
    }
    println!(
        "  to           {}",
        plan.destination
            .clone()
            .unwrap_or_else(|| backups.display().to_string())
    );
    println!("  kept for     {} days", plan.keep_days);
    // The key and where it points, never the secret. What an operator
    // needs from a report is "is there one, and is it the one I think" —
    // and a report gets pasted into issues.
    match config.s3() {
        Some(credentials) => println!(
            "  bucket key   {} · region {} · {}",
            credentials.access_key_id,
            credentials.region,
            credentials.endpoint.as_deref().unwrap_or("Amazon S3")
        ),
        None => println!("  bucket key   none — a path or ssh:// needs none"),
    }
    let attempt = crate::infra::backup::plan::last(&database).await;
    match attempt.ok_at {
        Some(at) => println!(
            "  last good    {} ({})",
            crate::shell::layouts::layout::exactly(at),
            attempt.note.as_deref().unwrap_or("no detail recorded")
        ),
        None => println!("  last good    none taken from this node"),
    }
    if let Some(reason) = &attempt.error {
        problems += 1;
        println!("  LAST FAILED  {reason}");
        if let Some(at) = attempt.at {
            println!(
                "               at {}",
                crate::shell::layouts::layout::exactly(at)
            );
        }
    }

    println!();
    println!("certificates");
    match crate::infra::edge::certs::load_all(&database).await {
        Ok(certificates) if certificates.is_empty() => {
            println!("  none yet — `serve` issues one on first start");
        }
        Ok(certificates) => {
            for certificate in &certificates {
                let days = (certificate.not_after - now_ms()) / 86_400_000;
                let state = if days < 0 {
                    problems += 1;
                    "EXPIRED".to_string()
                } else if days < 15 {
                    // Not yet a problem: the renewal loop has a
                    // fortnight and several attempts. Worth saying,
                    // because if it is still here next week it is.
                    format!("{days}d left")
                } else {
                    format!("{days}d left")
                };
                println!(
                    "  {:<38} {:<14} {state}",
                    certificate.domain,
                    short_issuer(&certificate.issuer)
                );
                println!("    covers: {}", certificate.names.join(", "));
            }
        }
        Err(error) => {
            println!("  unreadable: {error}");
            problems += 1;
        }
    }

    // The reason a certificate is missing is recorded beside the
    // domain, so an operator sees it here rather than in the journal.
    let domain = crate::infra::node::settings::domain(&database).await;
    if let Some(error) = crate::infra::node::settings::acme_error(&database).await {
        let name = domain.as_deref().unwrap_or("this node");
        println!("  last ACME failure for {name}:");
        println!("    {error}");
        problems += 1;
    }

    println!();
    println!("acme");
    if !crate::infra::node::settings::acme_enabled(&database).await {
        println!("  off — the local authority's certificate is served; the node page turns it on");
    } else if domain.is_none() {
        println!("  no domain set; nothing a public authority could validate");
    } else {
        println!("  directory  {}", config.acme.directory_url());
        if config.acme.is_staging() {
            println!("  (staging — its certificates are untrusted by design)");
        }
        match &config.acme.email {
            Some(email) => println!("  contact    {email}"),
            None => println!("  contact    (none — the authority cannot warn you before expiry)"),
        }
    }

    println!();
    println!("buckets");
    match crate::infra::node::settings::buckets_enabled(&database).await {
        false => println!("  off — no store of buckets is made or started here"),
        true => {
            println!(
                "  on — stores run Garage {} (GNU AGPLv3)",
                crate::domain::policies::garage::RELEASE
            );
            let stores = crate::infra::repositories::services::all(&database, None)
                .await
                .unwrap_or_default()
                .into_iter()
                .filter(|service| service.kind.is_store())
                .count();
            println!("  stores     {stores}");
        }
    }

    println!();
    println!("allowlists");
    for (name, door) in [
        ("console", crate::domain::values::allowlist::Door::Console),
        ("registry", crate::domain::values::allowlist::Door::Registry),
        ("ssh", crate::domain::values::allowlist::Door::Ssh),
    ] {
        match crate::infra::repositories::allowlists::of(&database, &door).await {
            Ok(list) => println!("  {name:<9} {}", crate::cli::allowlist::summary(&list)),
            Err(error) => {
                println!("  {name:<9} unreadable: {error}");
                problems += 1;
            }
        }
    }
    // What the kernel holds, asked of the kernel: a node that rebooted and
    // has not started yet has rows saying a port is closed and nothing
    // closing it.
    let gates = crate::infra::firewall::gates(&database)
        .await
        .unwrap_or_default();
    let restricted = gates
        .iter()
        .filter(|gate| !crate::domain::values::allowlist::is_everyone(&gate.networks))
        .count();
    println!(
        "  ports     {} guarded by the kernel, {restricted} of them not open to everyone",
        gates.len()
    );
    match crate::infra::firewall::in_force() {
        Ok(()) => println!(
            "  kernel    {} is jumped to from mangle PREROUTING",
            crate::infra::firewall::CHAIN
        ),
        Err(_) if restricted == 0 => {
            println!("  kernel    no rules, and none needed: every guarded port is open")
        }
        Err(reason) => {
            println!("  kernel    NO RULES — those ports are open to everyone: {reason}");
            problems += 1;
        }
    }
    if let Some(reason) = crate::infra::firewall::last_error(&database).await {
        println!("  last failure writing them:");
        println!("    {reason}");
        problems += 1;
    }

    println!();
    println!("projects");
    let networks = crate::infra::repositories::projects::network_indexes(&database)
        .await
        .map(|indexes| indexes.len())
        .unwrap_or_default();
    match crate::infra::isolation::in_force() {
        Ok(()) => println!(
            "  kernel    {networks} networks kept apart: {} from FORWARD, {} from INPUT",
            crate::infra::isolation::BETWEEN,
            crate::infra::isolation::INTO_THE_NODE
        ),
        Err(_) if networks == 0 => {
            println!("  kernel    no rules, and none needed: no project has a network yet")
        }
        Err(reason) => {
            println!("  kernel    NOT APART — every project reaches every other: {reason}");
            problems += 1;
        }
    }
    let in_the_way = match networks {
        0 => Vec::new(),
        _ => crate::infra::passage::in_the_way(),
    };
    match in_the_way.is_empty() {
        true if networks > 0 => println!(
            "  passing   containers are let out and answered: {} from the end of FORWARD, {} \
             from the end of INPUT",
            crate::infra::passage::THROUGH,
            crate::infra::passage::INTO
        ),
        true => {}
        false => {
            println!("  passing   IN THE WAY — what a container sends or is sent may not arrive:");
            for reason in &in_the_way {
                println!("    {reason}");
            }
            problems += in_the_way.len();
        }
    }
    let enforced = crate::infra::repositories::egress::by_network(&database)
        .await
        .unwrap_or_default();
    let limited = enforced
        .iter()
        .filter(|project| !project.destinations.is_anywhere())
        .count();
    let exits = enforced
        .iter()
        .filter(|project| !project.exits.is_empty())
        .count();
    if networks > 0 {
        println!(
            "  egress    {limited} of {networks} limited to their destinations ({}), the rest anywhere",
            crate::infra::isolation::LEAVING
        );
        println!("  exits     {exits} of {networks} leave through chosen nodes, the rest through their own");
    }
    if let Some(reason) = crate::infra::isolation::last_error(&database).await {
        println!("  last failure writing them:");
        println!("    {reason}");
        problems += 1;
    }

    println!();
    println!("dns");
    let answers_dns = crate::infra::network::capability::provides(
        &database,
        crate::domain::values::capability::Capability::Dns,
    )
    .await;
    if answers_dns {
        for pointing in crate::infra::dns::names::where_each_points(&database).await {
            let leads: Vec<String> = pointing
                .addresses
                .iter()
                .map(|address| address.to_string())
                .collect();
            let leads = leads.join(", ");
            if pointing.addresses.is_empty() {
                println!("  answers as {:<30} DOES NOT RESOLVE", pointing.name);
                problems += 1;
            } else if pointing.here {
                println!("  answers as {:<30} {leads}", pointing.name);
            } else {
                println!(
                    "  answers as {:<30} POINTS ELSEWHERE: {leads}",
                    pointing.name
                );
                problems += 1;
            }
        }
    }
    match crate::infra::dns::what_this_node_serves(&database).await {
        Err(error) => {
            println!("  unreadable: {error}");
            problems += 1;
        }
        Ok(served) if !answers_dns => {
            println!("  off — turned on from the node page, as Answer DNS");
            if !served.is_empty() {
                println!("  {} zone(s) waiting for it", served.len());
            }
        }
        Ok(served) if served.is_empty() => {
            println!("  on, and no zone to answer for — port 53 stays closed until there is one");
        }
        Ok(served) => {
            for address in crate::infra::dns::server::addresses(&config) {
                let first = served[0].zone.name.to_string();
                match crate::infra::dns::probe(address, &first).await {
                    Ok(serial) => println!("  {address:<22} answering ({first} serial {serial})"),
                    Err(reason) => {
                        println!("  {address:<22} NOT ANSWERING: {reason}");
                        problems += 1;
                    }
                }
            }
            for zone in served.iter() {
                println!(
                    "  zone {:<34} serial {:<11} {} record(s), name servers: {}",
                    zone.zone.name.as_str(),
                    zone.zone.serial,
                    zone.records.len(),
                    match zone.name_servers.is_empty() {
                        true => "none".to_string(),
                        false => zone.name_servers.join(", "),
                    }
                );
                if !zone.zone.is_ours() {
                    continue;
                }
                use crate::domain::entities::dns_zone::DelegationStatus;
                match zone
                    .zone
                    .delegation
                    .as_ref()
                    .map(|seen| seen.against(&zone.name_servers))
                {
                    None => println!("       registrar: not checked yet"),
                    Some(seen) => {
                        let what = match seen.status {
                            DelegationStatus::Here => "delegated here".to_string(),
                            DelegationStatus::Partly => {
                                problems += 1;
                                format!("PARTLY: {}", seen.delegated.join(", "))
                            }
                            DelegationStatus::Elsewhere => {
                                problems += 1;
                                format!("POINTS ELSEWHERE: {}", seen.delegated.join(", "))
                            }
                            DelegationStatus::Unregistered => {
                                problems += 1;
                                "NOT REGISTERED: the parent zone has never heard of it".to_string()
                            }
                            DelegationStatus::Unknown => {
                                format!("not known: {}", seen.reason.as_deref().unwrap_or_default())
                            }
                        };
                        println!(
                            "       registrar: {what} (asked {})",
                            crate::shell::layouts::layout::exactly(seen.checked_at)
                        );
                    }
                }
            }
        }
    }

    println!();
    println!("network");
    // The one place `join` can be checked from. Everything it wrote is
    // on this machine, and until there is a tunnel there is nothing to
    // ask the other node — so what an operator needs is this printed
    // back rather than a connection test that cannot exist yet.
    match crate::infra::network::me(&database).await {
        Ok(Some(me)) => {
            println!("  this node   {} ({})", me.name, me.id);
            println!("  kind        {}", me.kind.as_str());
            println!(
                "  reachable   {}",
                me.endpoint.as_deref().unwrap_or("(no address to dial)")
            );
            println!(
                "  overlay     {}",
                me.overlay_ip.as_deref().unwrap_or("(not on one)")
            );
            println!(
                "  public key  {}",
                me.public_key.as_deref().unwrap_or("(none yet)")
            );
        }
        Ok(None) => {
            // Convergent on the next start, so it is worth saying and
            // not worth failing over.
            println!("  this node has no row of its own yet; `serve` writes one");
        }
        Err(error) => {
            println!("  unreadable: {error}");
            problems += 1;
        }
    }

    match crate::infra::network::authorities(&database).await {
        Ok(authorities) if authorities.is_empty() => {
            println!("  takes instructions from nobody");
        }
        Ok(authorities) => {
            for authority in &authorities {
                println!(
                    "  authority   {} {}",
                    authority.node_id,
                    if authority.live() {
                        "allowed"
                    } else {
                        "revoked"
                    }
                );
            }
        }
        Err(error) => {
            println!("  authorities unreadable: {error}");
            problems += 1;
        }
    }

    // What the kernel says, not what this process asked for. An
    // overlay reported from a struct filled in at startup would answer
    // "did I try", and the question is whether packets move.
    //
    // The port included. It was printed from the configuration file
    // under this very comment: the peers below were the kernel's and
    // the number above them was not, so a node listening on something
    // other than what its file says reported the file. Now the file is
    // named only where there is no interface to ask.
    match crate::infra::network::tunnel::observed() {
        Ok(interface) if interface.peers.is_empty() => {
            println!(
                "  interface   {} on udp/{}",
                crate::infra::network::tunnel::INTERFACE,
                interface.port
            );
            println!("  no peers configured on it");
        }
        Ok(interface) => {
            println!(
                "  interface   {} on udp/{}",
                crate::infra::network::tunnel::INTERFACE,
                interface.port
            );
            for peer in &interface.peers {
                println!(
                    "  peer        {} {}",
                    peer.public_key,
                    match peer.last_handshake {
                        Some(at) => {
                            let ago = (now_ms() / 1000).saturating_sub(at as i64);
                            format!(
                                "handshake {ago}s ago, {} in / {} out",
                                peer.rx_bytes, peer.tx_bytes
                            )
                        }
                        // The failure an operator most needs to tell
                        // apart from working: configured, and never
                        // once heard from.
                        None => "NEVER SHAKEN HANDS".to_string(),
                    }
                );
                if let Some(endpoint) = &peer.endpoint {
                    println!("              at {endpoint}");
                }
                // **The two fields the comparison turns on.** A peer that
                // reads as different at every start is reconfigured at
                // every start, and until these were printed there was no
                // way to say which field it was — `holds` has been taught
                // twice already, once about a clamped key and once about a
                // keepalive of nought.
                println!(
                    "              keepalive {} · allowed {}",
                    match peer.keepalive {
                        0 => "off".to_string(),
                        seconds => format!("{seconds}s"),
                    },
                    match peer.allowed_ips.is_empty() {
                        true => "nothing".to_string(),
                        false => peer.allowed_ips.join(", "),
                    }
                );
            }
            if interface.peers.iter().any(|peer| !peer.live()) {
                problems += 1;
            }
        }
        Err(error) => {
            // Not counted: a node on no overlay has no interface, and
            // saying so is not the same as something being wrong. Where
            // this node would listen is what there is to say here: the
            // port it moved to, or the file's if it never has.
            println!(
                "  interface   {} would be udp/{}",
                crate::infra::network::tunnel::INTERFACE,
                crate::infra::network::port::own(&database, &config).await
            );
            println!("  not up: {error}");
        }
    }

    match crate::infra::network::all(&database).await {
        Ok(nodes) => {
            for node in nodes.iter().filter(|node| !node.is_self) {
                // The relationship, not the machine — the same rule the
                // console follows, and it was applied there and not
                // here. This node printed `private` for a machine whose
                // own `doctor`, two terminals away, said `public`. Both
                // were right; the pair was nonsense.
                println!(
                    "  knows       {} ({}) {}",
                    node.name,
                    node.id,
                    match &node.overlay_ip {
                        Some(address) => format!("on the overlay at {address}"),
                        None => "no address for it yet".to_string(),
                    }
                );

                // And whether this node can *reach* it — which the design
                // said was impossible until somebody measured it. A verified
                // call over the overlay is what makes the doorbell work and
                // what will make reading a remote copy's log possible, so
                // the state of that channel belongs where somebody looking
                // for a reason will find it.
                println!("              channel   {}", channel_to(node).await);

                // Where this node dials it, when that is nowhere: the fact
                // behind a tunnel that works only while the other side
                // calls, and behind a node offered as an edge that the
                // world cannot dial. Printed and not counted: it is that
                // node's name to mend, and this one works around it.
                if let Some(host) = node
                    .endpoint
                    .as_deref()
                    .and_then(|endpoint| endpoint.rsplit_once(':'))
                    .map(|(host, _)| host)
                {
                    let resolved: Vec<std::net::IpAddr> = tokio::net::lookup_host((host, 0))
                        .await
                        .map(|addresses| addresses.map(|address| address.ip()).collect())
                        .unwrap_or_default();
                    if let Some(address) = crate::infra::network::tunnel::dialled_nowhere(
                        &resolved,
                        &crate::infra::network::lan::held(),
                    ) {
                        println!(
                            "              dialled   NOWHERE — {host} resolves to {address}, a private \
                             address this machine is not on. It is reached where it calls from, \
                             and only while it calls; and it offers to answer for names at an \
                             address the world cannot dial."
                        );
                    }
                }

                // What it is running, and what it was asked to run. A
                // node behind the rest of the network is not a fault —
                // it may have been asked a minute ago — so this is
                // printed and never counted. What it answers is the
                // question somebody pastes into an issue: which of these
                // machines is on which binary.
                let running = node.version.as_deref().unwrap_or("not reported");
                match node.wanted_version.as_deref() {
                    Some(wanted) if !crate::infra::update::is_release(wanted, running) => {
                        println!("              version   {running}, asked for {wanted}")
                    }
                    _ => println!("              version   {running}"),
                }
                // And why the last update did not take, in the words of
                // the machine that tried it — the one thing the errand
                // path cannot carry back, because it is settled before
                // the install begins.
                if let Some(note) = node.update_note.as_deref().filter(|note| !note.is_empty()) {
                    println!("              update    {note}");
                }
            }
        }
        Err(error) => {
            println!("  nodes unreadable: {error}");
            problems += 1;
        }
    }
    // Two nodes claiming one overlay address, which the census refuses to
    // write rather than letting the unique index fail in a warning nobody
    // reads. A peer that can never work, so it counts.
    if let Some(said) = crate::infra::network::roster::conflicts(&database).await {
        problems += 1;
        println!("  ADDRESS CLASH {said}");
    }

    // What is actually happening with each node, which is the kernel's
    // peers and the rows crossed — and until now they were printed as two
    // lists nothing joined, so a row with no peer and a peer with no row
    // both read as silence.
    if let (Ok(interface), Ok(Some(me))) = (
        crate::infra::network::tunnel::observed(),
        crate::infra::network::me(&database).await,
    ) {
        let nodes = crate::infra::network::all(&database)
            .await
            .unwrap_or_default();
        let repairs = crate::infra::network::repair::last(&database)
            .await
            .unwrap_or_default();
        let held = crate::infra::network::lan::held();
        for paired in crate::infra::network::tunnel::pair(&me, &nodes, &interface, &held) {
            use crate::infra::network::tunnel::Path;
            let said = match &paired.path {
                Path::Session { ago, at } => match at {
                    Some(at) => format!("session {ago}s ago, via {at}"),
                    None => format!("session {ago}s ago"),
                },
                // A keepalive and no keys: the tunnel node-0 called a
                // session for 94 minutes on 2026-11-23.
                Path::Stale { ago, at } => {
                    problems += 1;
                    match at {
                        Some(at) => format!("STALE — last handshake {ago}s ago, via {at}"),
                        None => format!("STALE — last handshake {ago}s ago"),
                    }
                }
                // The one that is a fault: this node thinks it can
                // reach that one, and never has.
                Path::Dialling { at } => {
                    problems += 1;
                    format!("DIALLING {at} — never answered")
                }
                // Healthy: that node dials this one. The asymmetry is
                // the design, not a shortfall.
                Path::Waiting => "waiting for it to dial in".into(),
                // Geometry, not a failure — and unnamed it looks
                // exactly like something broken.
                Path::Nowhere => "no path — both private, and not on one network".into(),
                Path::Unexplained { public_key } => {
                    format!("a peer no row explains: {public_key}")
                }
                Path::NotOnTheOverlay => "not on the overlay yet".into(),
            };
            match paired.name.is_empty() {
                true => println!("  path        {said}"),
                false => println!("  path        {} — {said}", paired.name),
            }
            // And what the repair loop last did about it, which is the
            // other half of the answer when the path is not a session.
            if let Some(repair) = repairs.get(&paired.node_id) {
                println!(
                    "              repair    {}, {}s ago",
                    repair.did,
                    (now_ms() - repair.at).max(0) / 1000
                );
            }
        }
    }

    println!();
    println!("install steps");
    let entries = ledger::all(&database).await.unwrap_or_default();
    for (step, state, is_problem) in step_states(&entries) {
        if is_problem {
            problems += 1;
        }
        println!("  {step:<12} {state}");
    }

    database.close().await?;
    finish(problems)
}

/// One line per step: what it is, how it reads, and whether it counts
/// against the node.
///
/// Pure, and separated from the printing for exactly one reason: the
/// decisions here — an interrupted step is a problem, a missing one is
/// too — are worth testing without a machine that happens to be
/// Linux and happens to be root.
fn step_states(entries: &[ledger::Entry]) -> Vec<(&'static str, String, bool)> {
    Step::ALL
        .iter()
        .map(|step| {
            let entry = entries.iter().find(|entry| entry.step == step.as_str());
            let (state, problem) = match entry.map(|e| e.status) {
                Some(Status::Done) => ("done".to_string(), false),
                Some(Status::Running) => ("INTERRUPTED — re-run install".to_string(), true),
                Some(Status::Failed) => (
                    match entry.and_then(|e| e.detail.clone()) {
                        Some(detail) => format!("FAILED — {detail}"),
                        None => "FAILED".to_string(),
                    },
                    true,
                ),
                None => ("pending — run install".to_string(), true),
            };
            (step.as_str(), state, problem)
        })
        .collect()
}

/// A directory URL is what gets stored, and it is unreadable in a
/// column. The well-known ones get a name; anything else keeps its
/// host, which is the part that identifies it.
/// Whether this node can reach that one over the overlay, verified.
///
/// Dialled by the name every node has and checked against the authority
/// that node presented — so a private node with no domain is verified too,
/// which is the whole of phase 9. The call is a plain `GET /`: what is
/// being tested is the handshake and the name, and any answer at all
/// proves both.
async fn channel_to(node: &crate::infra::network::Node) -> String {
    if node.ca_pem.is_none() {
        return "not yet — it has not reported since this version".to_string();
    }
    let started = std::time::Instant::now();
    match crate::infra::network::call::to_node(node, "/", None, None).await {
        Ok(status) => format!(
            "verified in {} ms (answered {})",
            started.elapsed().as_millis(),
            status.as_u16()
        ),
        Err(error) => format!("{error}"),
    }
}

fn short_issuer(issuer: &str) -> String {
    match issuer {
        "self-signed" => "self-signed".to_string(),
        url if url.contains("acme-staging-v02.api.letsencrypt.org") => {
            "letsencrypt-staging".to_string()
        }
        url if url.contains("acme-v02.api.letsencrypt.org") => "letsencrypt".to_string(),
        url => url.split('/').nth(2).unwrap_or(url).to_string(),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

fn describe(exists: bool, path: &Path) -> String {
    if exists {
        path.display().to_string()
    } else {
        format!("{} (absent)", path.display())
    }
}

/// Exit code, because `doctor` is a thing a script runs: 0 when the
/// node is in the state it claims, 1 when a human needs to look.
fn finish(problems: usize) -> anyhow::Result<i32> {
    println!();
    if problems == 0 {
        println!("no problems found");
        Ok(0)
    } else {
        println!("{problems} problem(s) found");
        Ok(1)
    }
}

/// The most recent database copy an update took, and how many there
/// are.
///
/// Counted rather than pruned: a copy of somebody's database is not a
/// thing this node deletes on its own, and the number is what tells an
/// operator whether the directory is worth looking at. `VACUUM INTO`
/// writes one per update and nothing has ever removed one.
fn newest_backup(directory: &std::path::Path) -> Option<(std::path::PathBuf, usize)> {
    let mut copies: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(directory)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|kind| kind == "db"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    copies.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let count = copies.len();
    copies.into_iter().next().map(|(_, path)| (path, count))
}

/// What each database whose primary is here has not archived.
///
/// Read off the server's own `archive_status`, so it answers with the
/// server stopped too — which is when somebody runs this.
async fn archives(database: &wabot::sqlite::SqliteDatabase, config: &Config) -> usize {
    let (Ok(services), Ok(projects)) = (
        crate::infra::repositories::services::all(database, None).await,
        crate::infra::repositories::projects::all(database).await,
    ) else {
        return 0;
    };
    let now = now_ms();
    let mut problems = 0;
    for service in services
        .iter()
        .filter(|service| service.kind == crate::domain::entities::service::Kind::Postgres)
    {
        let Some(project) = projects.iter().find(|p| p.id == service.project_id) else {
            continue;
        };
        let Ok(Some(row)) =
            crate::infra::repositories::databases::of_service(database, &service.id).await
        else {
            continue;
        };
        let container = crate::domain::entities::replica::container_id_for(
            &project.slug,
            &service.slug,
            row.primary_slot,
        );
        let pgdata = crate::infra::repositories::volumes::directory(
            &config.node.data_dir,
            &container,
            crate::domain::policies::postgres::VOLUME,
        );
        if !pgdata.exists() {
            continue;
        }
        let waiting =
            crate::infra::deploy::database::waiting_to_archive(&config.node.data_dir, &container);
        match (
            waiting.since,
            crate::domain::policies::wal::stuck(waiting.since, now),
        ) {
            (Some(since), true) => {
                problems += 1;
                println!(
                    "  ARCHIVE     {container}  {} segments waiting since {} — the command fails; \
                     the database's log says why",
                    waiting.segments,
                    crate::shell::layouts::layout::exactly(since)
                );
            }
            _ => println!("  archive     {container}  {} waiting", waiting.segments),
        }
    }
    problems
}

/// Whether a memory ceiling written into the spec will be honoured.
///
/// cgroup v2, mounted, with the `memory` controller available to a
/// child cgroup. All three matter and the third is the one that catches
/// people out: a v2 tree exists, and `memory` is missing from
/// `cgroup.subtree_control`, so crun writes `memory.max` into a
/// directory that has no such file.
///
/// Where this is false the limit is not refused — it is **ignored**.
/// The container starts, the page says 128 MB, and the process takes
/// the machine.
fn cgroup_memory_works() -> bool {
    // v2 is a single hierarchy at this path with this file in it. On a
    // v1 machine the path exists and the file does not.
    std::fs::read_to_string("/sys/fs/cgroup/cgroup.controllers")
        .map(|controllers| controllers.split_whitespace().any(|name| name == "memory"))
        .unwrap_or(false)
}

fn cgroup_memory() -> String {
    match std::fs::read_to_string("/sys/fs/cgroup/cgroup.controllers") {
        Ok(controllers) => match controllers.split_whitespace().any(|name| name == "memory") {
            true => "v2, memory controller available".to_string(),
            false => format!(
                "v2, but no memory controller ({}) — a memory ceiling would be ignored",
                controllers.trim()
            ),
        },
        Err(_) => "not cgroup v2 — a memory ceiling would be ignored".to_string(),
    }
}

/// What the machine and its runtime are, which needs no database.
///
/// Its own function so it runs **before** an install too. `doctor` on a
/// fresh machine stopped at the missing database and never got here, and
/// this is the part somebody runs it for before installing — the book of
/// use cases says so at 1.4. Found on a VM node.
fn machine_and_runtime(config: &Config) -> usize {
    let mut problems = 0usize;
    println!();
    println!("machine");
    // Ports are skipped when the node holds them: a running node
    // failing its own port check would be a healthy node reading as
    // broken.
    let node_running = crate::infra::bootstrap::service::is_active();
    for check in crate::infra::bootstrap::preflight::run(
        config.edge.https_port,
        config.edge.http_port,
        !node_running,
    ) {
        if check.blocks() {
            problems += 1;
        }
        println!("  {check}");
    }
    if node_running {
        println!("  ok    ports          held by the running node");
    }

    println!();
    println!("runtime");
    let runtime = crate::infra::bootstrap::runtime::status();
    println!(
        "  containerd  {}",
        runtime
            .containerd
            .clone()
            .unwrap_or_else(|| "absent".into())
    );
    println!(
        "  crun        {}",
        runtime.crun.clone().unwrap_or_else(|| "absent".into())
    );
    println!(
        "  socket      {}",
        if runtime.socket {
            crate::infra::bootstrap::runtime::SOCKET.to_string()
        } else {
            format!("{} (absent)", crate::infra::bootstrap::runtime::SOCKET)
        }
    );
    let missing = crate::infra::bootstrap::runtime::missing_programs();
    if !missing.is_empty() {
        // Not a containerd problem, and it looks like one: the
        // container starts and then fails to get an address.
        println!(
            "  missing     {} — no container can get a network",
            missing
                .iter()
                .map(|program| program.command)
                .collect::<Vec<_>>()
                .join(", ")
        );
        problems += 1;
    }
    if !runtime.ready() {
        // Not counted as a problem: nothing deploys containers yet, so
        // a node without containerd is incomplete rather than broken.
        println!("  (no containers can run until all three are present)");
    }

    // A memory ceiling is a cgroup, and a cgroup v2 tree with the
    // memory controller is what crun writes it into. Where there is
    // none the limit is *silently ignored* — the container starts,
    // the page says 128 MB, and the process takes the machine. That is
    // the failure this line exists to make visible, and it is one this
    // report can answer without asking containerd anything.
    println!("  cgroups     {}", cgroup_memory());
    if !cgroup_memory_works() {
        problems += 1;
    }
    let guard = crate::infra::runtime::guard::read();
    println!(
        "  guard       {}",
        crate::infra::runtime::guard::summary(guard.as_ref())
    );
    // Only while the node runs: `serve` is what makes it, so a machine
    // before its first start is incomplete rather than unprotected.
    if node_running && guard.is_none_or(|guard| guard.limits.memory.is_none()) {
        problems += 1;
    }
    // Not counted: it matters only to a Valkey store, and a node updated
    // without running `install` again would otherwise read as broken.
    println!(
        "  kernel      {}",
        crate::infra::bootstrap::kernel::describe(crate::infra::bootstrap::kernel::overcommit())
    );
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::InstallArgs;

    /// A node under a temporary directory, with ACME off.
    ///
    /// Off is not incidental: a test that reaches a certificate
    /// authority is slow, flaky, and — for a domain nobody here owns —
    /// spends somebody's rate limit to be told no. The ACME path is
    /// exercised against a real domain by hand, and by the unit tests
    /// in `edge::acme` that stop short of the network.
    fn config_in(dir: &Path) -> Config {
        let mut config = Config::default();
        config.node.data_dir = dir.join("data");
        config.seed_acme(false);
        config
    }

    #[tokio::test]
    async fn an_uninstalled_node_reports_a_problem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let code = run(config_in(dir.path()), &dir.path().join("config.toml"))
            .await
            .expect("doctor");
        assert_eq!(code, 1, "no database means something to fix");
    }

    /// The decisions `doctor` makes about a step, tested without
    /// needing the machine underneath to be a Linux node running as
    /// root — which the preflight section correctly refuses on a
    /// developer's laptop.
    #[test]
    fn a_missing_step_is_a_problem() {
        let states = step_states(&[]);
        assert_eq!(states.len(), Step::ALL.len());
        assert!(states
            .iter()
            .all(|(_, state, problem)| *problem && state.contains("run install")));
    }

    /// Every step the ledger lists is one `install` records.
    ///
    /// **Shipped otherwise**: `preflight` and `certificate` were declared
    /// as a plan and never recorded, so every install ended by saying they
    /// were not implemented and every `doctor` listed them that way, long
    /// after both ran. Found on a VM node.
    #[test]
    fn every_step_is_one_install_records() {
        let install = include_str!("install.rs");
        for step in Step::ALL {
            let variant = format!("{step:?}");
            assert!(
                install.contains(&format!("Step::{variant}")),
                "{step} is listed and install never records it"
            );
        }
    }

    #[test]
    fn an_interrupted_step_outranks_a_missing_one() {
        let entries = vec![ledger::Entry {
            step: "database".into(),
            status: Status::Running,
            detail: None,
            updated_at: 0,
        }];
        let (_, state, problem) = step_states(&entries)
            .into_iter()
            .find(|(step, _, _)| *step == "database")
            .expect("database is a step");
        assert!(problem);
        assert!(state.contains("INTERRUPTED"), "{state}");
    }

    #[test]
    fn a_failed_step_carries_its_reason_into_the_report() {
        let entries = vec![ledger::Entry {
            step: "runtime".into(),
            status: Status::Failed,
            detail: Some("checksum mismatch".into()),
            updated_at: 0,
        }];
        let (_, state, problem) = step_states(&entries)
            .into_iter()
            .find(|(step, _, _)| *step == "runtime")
            .expect("runtime is a step");
        assert!(problem);
        assert!(state.contains("checksum mismatch"), "{state}");
    }

    /// A finished install has nothing to report about its steps.
    #[test]
    fn a_complete_ledger_is_clean() {
        let entries: Vec<ledger::Entry> = Step::ALL
            .iter()
            .map(|step| ledger::Entry {
                step: step.as_str().to_string(),
                status: Status::Done,
                detail: None,
                updated_at: 0,
            })
            .collect();
        assert!(
            step_states(&entries).iter().all(|(_, _, problem)| !problem),
            "a finished install is clean"
        );
    }

    /// A run that died halfway has to be visible, or the operator's
    /// only clue is that something does not work.
    #[tokio::test]
    async fn an_interrupted_step_is_a_problem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config_path = dir.path().join("config.toml");
        let config = config_in(dir.path());

        crate::cli::install::run(config.clone(), &config_path, InstallArgs::none())
            .await
            .expect("install");

        let database = crate::infra::db::open(&config.database_path())
            .await
            .expect("open");
        ledger::record(&database, Step::Database, Status::Running, None)
            .await
            .expect("record");
        database.close().await.expect("close");

        assert_eq!(run(config, &config_path).await.expect("doctor"), 1);
    }
}
