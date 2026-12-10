//! What each node chosen to answer for a name is told, this one included,
//! and what a node makes of it.
//!
//! This node's own routes were built from its rows and another node's from
//! an instruction, so whatever the instruction did not carry worked here
//! and nowhere else: who may connect, a redirect and a store's public half
//! each went that way. One builder now, and one reading of what it built.

use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::port::Port;
use crate::domain::entities::redirect::Redirect;
use crate::domain::entities::service::Service;
use crate::domain::errors::{PlatformError, PlatformResult};
use crate::domain::policies::garage;
use crate::domain::values::allowlist::Door;
use crate::infra::config::Config;
use crate::infra::deploy::upstreams::{self, Reader};
use crate::infra::edge::routes::{self, Upstream};
use crate::infra::network::errand;
use crate::infra::network::Node;
use crate::infra::repositories::{allowlists, edges, object_stores, ports, redirects, replicas};

/// One name on one node, and the whole of what that node does for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    pub hostname: String,
    pub node: String,
    pub here: bool,
    pub edge: errand::Edge,
}

/// Every node chosen to answer for one of this service's names, and what
/// each is told.
///
/// The upstreams are the one thing that differs by who reads them: a copy
/// is reached on the bridge by its own node and on the overlay by every
/// other. Everything else is the same sentence for all of them.
pub async fn said(database: &SqliteDatabase, service: &Service) -> PlatformResult<Vec<Told>> {
    if !service.is_ours() {
        return Ok(Vec::new());
    }
    let chosen = edges::of_service(database, &service.id).await?;
    if chosen.is_empty() {
        return Ok(Vec::new());
    }
    let nodes = crate::infra::network::all(database)
        .await
        .map_err(|error| PlatformError::Refused(error.to_string()))?;
    let me = nodes
        .iter()
        .find(|node| node.is_self)
        .map(|node| node.id.clone());
    let placements = replicas::of_service(database, &service.id).await?;
    let declared = ports::of_service(database, &service.id).await?;
    let redirects = redirects::of_service(database, &service.id).await?;
    let list = allowlists::admitted(database, &Door::Service(service.id.clone())).await?;
    let carried: Vec<String> = list
        .networks()
        .iter()
        .map(crate::domain::values::allowlist::written)
        .collect();
    let everyone = list.is_everyone();
    let public_buckets = match service.kind.is_store() {
        true => object_stores::public_bucket_names(database).await?,
        false => Vec::new(),
    };
    // Only another node needs this node's authority, to reach it as a
    // co-edge.
    let mine = match chosen.iter().any(|(_, node)| Some(node) != me.as_ref()) {
        true => crate::infra::edge::certs::ca_certificate_pem(database)
            .await
            .ok(),
        false => None,
    };

    let mut told = Vec::new();
    for (hostname, node_id) in &chosen {
        let here = Some(node_id) == me.as_ref();
        let reader = match here {
            true => Reader::Here,
            false => Reader::Elsewhere,
        };
        let container_port = port_of(hostname, &declared, &redirects);
        let reached = |port: u16| upstreams::upstreams(reader, &placements, &nodes, port);
        // **An edge that would ignore the list is not given the name.** One
        // older than allowlists does not read the field and serves
        // everyone, so a restricted name is withdrawn from it instead. A
        // name open to everyone loses nothing there.
        let reads_lists = here
            || nodes
                .iter()
                .find(|node| &node.id == node_id)
                .is_some_and(|node| errand::reads_allowlists(node.version.as_deref()));
        let edge = match everyone || reads_lists {
            true => errand::Edge {
                hostname: hostname.clone(),
                upstreams: container_port.map(reached).unwrap_or_default(),
                peers: co_edges(&chosen, &nodes, hostname, node_id, mine.as_deref()),
                secret: edges::secret_for(database, hostname).await.ok().flatten(),
                redirect_to: redirects
                    .iter()
                    .find(|redirect| &redirect.hostname == hostname)
                    .map(|redirect| redirect.target.clone()),
                allowed: Some(carried.clone()),
                s3_public: match service.kind.is_store() && container_port == Some(garage::S3_PORT)
                {
                    true => Some(match public_buckets.contains(hostname) {
                        true => reached(garage::WEB_PORT),
                        false => Vec::new(),
                    }),
                    false => None,
                },
                unrouted: service.kind.is_database(),
            },
            false => {
                tracing::debug!(
                    node = %node_id, %hostname,
                    "withdrawn: that node would serve the name to everyone"
                );
                withdrawal(hostname)
            }
        };
        told.push(Told {
            hostname: hostname.clone(),
            node: node_id.clone(),
            here,
            edge,
        });
    }
    Ok(told)
}

fn withdrawal(hostname: &str) -> errand::Edge {
    errand::Edge {
        hostname: hostname.to_string(),
        upstreams: Vec::new(),
        peers: Vec::new(),
        secret: None,
        redirect_to: None,
        allowed: None,
        s3_public: None,
        unrouted: false,
    }
}

/// The container port a name reaches: its own port's, or for a redirect
/// the port it sends people to.
///
/// A name on neither reaches nothing. An edge elsewhere used to be given
/// the service's first named port for it, which this node never routed.
fn port_of(hostname: &str, declared: &[Port], redirects: &[Redirect]) -> Option<u16> {
    declared
        .iter()
        .find(|port| port.hostname.as_deref() == Some(hostname))
        .or_else(|| {
            let redirect = redirects
                .iter()
                .find(|redirect| redirect.hostname == hostname)?;
            declared.iter().find(|port| port.id == redirect.port_id)
        })
        .map(|port| port.container_port)
}

/// The other nodes answering for a name, and what to reach each with.
fn co_edges(
    chosen: &[(String, String)],
    nodes: &[Node],
    hostname: &str,
    telling: &str,
    mine: Option<&str>,
) -> Vec<errand::Peer> {
    let mut peers = Vec::new();
    for (name, node_id) in chosen {
        if name != hostname || node_id == telling {
            continue;
        }
        let Some(node) = nodes.iter().find(|node| &node.id == node_id) else {
            continue;
        };
        let ca = match node.is_self {
            true => mine.map(str::to_string),
            false => node.ca_pem.clone(),
        };
        let (Some(overlay_ip), Some(public_key), Some(ca_pem)) =
            (node.overlay_ip.clone(), node.public_key.clone(), ca)
        else {
            tracing::debug!(
                node = %node.id, %hostname,
                "not carried as a co-edge: no address, key or authority for it"
            );
            continue;
        };
        peers.push(errand::Peer {
            node_id: node.id.clone(),
            name: node.name.clone(),
            overlay_ip,
            public_key,
            ca_pem,
        });
    }
    peers
}

/// What a node does for a name it was told about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Route(Upstream),
    /// Held, with its certificate and its challenges, and nothing sent
    /// anywhere: a database's name, which is not an HTTP name.
    Held,
    Withdrawn,
}

/// The one reading of an instruction, on the node that built it and on
/// every other.
pub fn answer(edge: &errand::Edge) -> Answer {
    let upstreams = addresses(&edge.upstreams);
    // Nothing to send it to is not a route. Answering 404 is truthful; a
    // name pointing at an empty list is a request that hangs.
    if upstreams.is_empty() {
        return Answer::Withdrawn;
    }
    if edge.unrouted {
        return Answer::Held;
    }
    Answer::Route(match (&edge.redirect_to, &edge.s3_public) {
        (Some(target), _) => Upstream::Redirect(target.clone()),
        (None, Some(public)) => Upstream::S3 {
            api: upstreams,
            public: addresses(public),
        },
        (None, None) => Upstream::Proxy(upstreams),
    })
}

fn addresses(written: &[String]) -> Vec<std::net::SocketAddr> {
    written
        .iter()
        .filter_map(|address| match address.parse() {
            Ok(parsed) => Some(parsed),
            Err(_) => {
                tracing::warn!(%address, "upstream skipped: not an address");
                None
            }
        })
        .collect()
}

fn allowed(edge: &errand::Edge) -> Option<Vec<ipnet::IpNet>> {
    edge.allowed
        .as_ref()
        .map(|lines| allowlists::uncarried(&lines.join(",")))
}

/// This node's own routes for its services' names, from what it would
/// tell any other node chosen for them. Returns the names it routed and
/// the names it redirects.
pub async fn route_own(
    database: &SqliteDatabase,
    services: &[Service],
) -> PlatformResult<(Vec<String>, Vec<String>)> {
    let (mut proxied, mut redirected) = (Vec::new(), Vec::new());
    for service in services.iter().filter(|service| service.is_ours()) {
        for told in said(database, service).await? {
            if !told.here {
                continue;
            }
            let Answer::Route(upstream) = answer(&told.edge) else {
                continue;
            };
            routes::upsert_own(
                database,
                &told.hostname,
                &upstream,
                &service.id,
                allowed(&told.edge).as_deref(),
            )
            .await?;
            match upstream {
                Upstream::Redirect(_) => redirected.push(told.hostname),
                _ => proxied.push(told.hostname),
            }
        }
    }
    Ok((proxied, redirected))
}

/// Answer for a name here for the node that owns it, or stop.
///
/// Two halves. *Record* is what only another node's instruction leaves:
/// the claim, the other nodes answering for the name, and the instruction
/// as it arrived. *Converge* makes the route match it.
///
/// **The claim comes first.** A name belongs to one authority, and a
/// second claim is refused rather than merged — two nodes pointing one
/// hostname at different backends is not a conflict anything can resolve.
/// The refusal names who holds it. Claiming again a name this authority
/// already holds succeeds: an errand sent twice must not fail the second
/// time.
pub async fn hold(
    database: &SqliteDatabase,
    config: &Config,
    container: &Container,
    authority: &str,
    arrived: Arrived,
) -> Result<(), String> {
    let edge = &arrived.said;
    if edge.hostname.trim().is_empty() {
        return Err("that errand names no hostname".into());
    }
    record(database, config, authority, &arrived).await?;
    converge(database, edge)
        .await
        .map_err(|error| error.to_string())?;
    reload(container).await;
    if answer(edge) != Answer::Withdrawn {
        tracing::info!(
            hostname = %edge.hostname,
            upstreams = edge.upstreams.len(),
            %authority,
            "serving a name for another node"
        );
    }
    Ok(())
}

pub type Arrived = crate::infra::deploy::hold::Arrived<errand::Edge>;

async fn record(
    database: &SqliteDatabase,
    config: &Config,
    authority: &str,
    arrived: &Arrived,
) -> Result<(), String> {
    let edge = &arrived.said;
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
    if let Err(error) = edges::remember_peers(database, &edge.hostname, &peer_ids).await {
        tracing::warn!(%error, hostname = %edge.hostname, "could not record who else serves it");
    }
    if let Some(secret) = &edge.secret {
        if let Err(error) = edges::accept_secret(database, &edge.hostname, secret).await {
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

    // As it arrived, so a node updated later finds what its older version
    // read past. Without the relay secret, which has its own row.
    crate::infra::network::keep_said(database, &edge.hostname, &arrived.kept_without(&["secret"]))
        .await
        .map_err(|error| error.to_string())
}

/// Make the route for a name held for another node match its instruction.
async fn converge(database: &SqliteDatabase, edge: &errand::Edge) -> PlatformResult<()> {
    match answer(edge) {
        Answer::Withdrawn => {
            routes::forget_for_other(database, &edge.hostname).await?;
            crate::infra::network::release(database, &edge.hostname)
                .await
                .map_err(|error| PlatformError::Refused(error.to_string()))?;
        }
        Answer::Held => {
            routes::forget_for_other(database, &edge.hostname).await?;
        }
        // `None` for the service: there is no local service behind this
        // name, and that absence is exactly what stops the local sync
        // from pruning the row — see `routes::retain_proxies`.
        Answer::Route(upstream) => {
            routes::upsert_for_other(
                database,
                &edge.hostname,
                &upstream,
                allowed(edge).as_deref(),
            )
            .await?;
        }
    }
    Ok(())
}

/// Every name held for another node, converged again on the instruction
/// kept for it. A boot's pass: a node that has just been updated reads
/// here what the version before it read past.
pub async fn converge_kept(database: &SqliteDatabase) -> usize {
    let kept = match crate::infra::network::said_kept(database).await {
        Ok(kept) => kept,
        Err(error) => {
            tracing::warn!(%error, "could not read the names held for other nodes");
            return 0;
        }
    };
    let mut converged = 0;
    for (hostname, said) in kept {
        let Ok(edge) = serde_json::from_str::<errand::Edge>(&said) else {
            tracing::warn!(%hostname, "the instruction kept for a name cannot be read");
            continue;
        };
        // A withdrawal is not kept: the claim it would be kept on is gone.
        match converge(database, &edge).await {
            Ok(()) => converged += 1,
            Err(error) => tracing::warn!(%hostname, %error, "could not route a name held here"),
        }
    }
    converged
}

/// Put the table the listener reads in step with the rows.
///
/// Writing the route row is not serving the name: the edge answers from
/// a table held in memory, and until something reloads it the node keeps
/// proxying to whatever it had.
///
/// The deployer out of the container, not a new one: a `Deployer::new`
/// has no handle on the live table, so it would write the database again
/// and change nothing. A node with no deployer registered has no
/// listener either, which is every test.
async fn reload(container: &Container) {
    match container.try_resolve::<crate::infra::deploy::Deployer>() {
        Ok(deployer) => deployer.sync_routes().await,
        Err(_) => tracing::debug!("no deployer here; the routes stay as they are"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(upstreams: &[&str]) -> errand::Edge {
        errand::Edge {
            hostname: "site.example".into(),
            upstreams: upstreams.iter().map(|up| up.to_string()).collect(),
            peers: Vec::new(),
            secret: None,
            redirect_to: None,
            allowed: None,
            s3_public: None,
            unrouted: false,
        }
    }

    fn address(written: &str) -> std::net::SocketAddr {
        written.parse().expect("an address")
    }

    use crate::domain::values::allowlist::Allowlist;
    use crate::infra::repositories::services;

    /// This node on the overlay, a node that agreed to answer for names,
    /// and a service with one copy here, running.
    async fn served_from_two_nodes() -> (SqliteDatabase, Service) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        crate::infra::network::ensure_self(&database, &Config::default())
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
        crate::infra::network::save(
            &database,
            &Node {
                update_note: None,
                version: Some("0.50.0".into()),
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
            },
        )
        .await
        .expect("the edge");
        let project = crate::infra::repositories::projects::create(&database, "demo")
            .await
            .expect("project");
        let service = services::create(
            &database,
            &project.id,
            "web",
            "docker.io/library/nginx:alpine",
            &[],
        )
        .await
        .expect("service");
        let copy = replicas::of_service(&database, &service.id)
            .await
            .expect("copies")
            .pop()
            .expect("its first copy");
        replicas::set_address(&database, &copy.id, Some("10.42.1.5"))
            .await
            .expect("running");
        (database, service)
    }

    async fn named(
        database: &SqliteDatabase,
        service: &Service,
        port: u16,
        hostname: &str,
    ) -> Port {
        let me = crate::infra::network::me(database)
            .await
            .expect("query")
            .expect("there")
            .id;
        let made = ports::create(
            database,
            &service.id,
            port,
            false,
            Some(hostname),
            &[me, "nd-edge".to_string()],
        )
        .await
        .expect("port");
        let copy = replicas::of_service(database, &service.id)
            .await
            .expect("copies")
            .pop()
            .expect("its copy");
        replicas::ensure_overlay_port_for(database, &copy.id, port)
            .await
            .expect("an overlay port");
        made
    }

    fn for_name<'a>(told: &'a [Told], hostname: &str, here: bool) -> &'a errand::Edge {
        &told
            .iter()
            .find(|told| told.hostname == hostname && told.here == here)
            .expect("told about it")
            .edge
    }

    /// This node's own route and another node's instruction came from two
    /// functions, and who may connect, a redirect and a store's public
    /// half each reached the first before the second. Whatever is said
    /// about a name is now said to every node chosen for it, this one
    /// included, and only how its copies are reached differs.
    #[tokio::test]
    async fn every_node_chosen_for_a_name_is_told_the_same_but_how_to_reach_its_copies() {
        let (database, service) = served_from_two_nodes().await;
        let port = named(&database, &service, 80, "web.example.com").await;
        let me = crate::infra::network::me(&database)
            .await
            .expect("query")
            .expect("there")
            .id;
        redirects::create(
            &database,
            &port,
            "www.web.example.com",
            &[me, "nd-edge".to_string()],
        )
        .await
        .expect("redirect");
        allowlists::set(
            &database,
            &Door::Service(service.id.clone()),
            &Allowlist::parse("203.0.113.5 office").expect("parsed"),
        )
        .await
        .expect("a list");

        let told = said(&database, &service).await.expect("said");
        assert_eq!(told.len(), 4, "two names on two nodes: {told:?}");
        for hostname in ["web.example.com", "www.web.example.com"] {
            let (mine, theirs) = (
                for_name(&told, hostname, true),
                for_name(&told, hostname, false),
            );
            assert_eq!(mine.upstreams, vec!["10.42.1.5:80".to_string()]);
            assert_eq!(theirs.upstreams.len(), 1, "{theirs:?}");
            assert!(theirs.upstreams[0].starts_with("10.42.0.1:"), "{theirs:?}");
            let but_reaching = |edge: &errand::Edge| errand::Edge {
                upstreams: Vec::new(),
                peers: Vec::new(),
                ..edge.clone()
            };
            assert_eq!(but_reaching(mine), but_reaching(theirs), "{hostname}");
            assert_eq!(mine.allowed, Some(vec!["203.0.113.5".to_string()]));
        }
        assert_eq!(
            for_name(&told, "www.web.example.com", true).redirect_to,
            Some("web.example.com".to_string())
        );
    }

    /// A redirect to the name of a service's second port was sent to an
    /// edge with where its first port answers, and this node routed it by
    /// the port it points at. A copy that answers on the second alone was
    /// redirected to here and withdrawn there.
    #[tokio::test]
    async fn a_redirect_is_told_where_the_port_it_points_at_answers() {
        let (database, service) = served_from_two_nodes().await;
        ports::create(
            &database,
            &service.id,
            80,
            false,
            Some("web.example.com"),
            &[],
        )
        .await
        .expect("the first named port");
        let admin = named(&database, &service, 3000, "admin.example.com").await;
        redirects::create(
            &database,
            &admin,
            "www.admin.example.com",
            &["nd-edge".to_string()],
        )
        .await
        .expect("redirect");

        let told = said(&database, &service).await.expect("said");
        let reached = replicas::of_service(&database, &service.id)
            .await
            .expect("copies")[0]
            .overlay_ports[&3000];
        assert_eq!(
            for_name(&told, "www.admin.example.com", false).upstreams,
            vec![format!("10.42.0.1:{reached}")]
        );
    }

    #[test]
    fn a_name_on_no_port_and_no_redirect_reaches_nothing() {
        let port = Port {
            id: "port-1".into(),
            service_id: "svc".into(),
            container_port: 80,
            host_port: None,
            hostname: Some("web.example.com".into()),
        };
        assert_eq!(
            port_of("web.example.com", std::slice::from_ref(&port), &[]),
            Some(80)
        );
        assert_eq!(port_of("old.example.com", &[port], &[]), None);
    }

    /// A database's name pointing at another node was sent there as any
    /// name is, and that node proxied HTTP to the database's port.
    #[tokio::test]
    async fn another_node_is_told_to_hold_a_databases_name_and_proxy_nothing() {
        let (database, service) = served_from_two_nodes().await;
        named(&database, &service, 5432, "orders.example.com").await;
        services::set_kind(
            &database,
            &service.id,
            crate::domain::entities::service::Kind::Postgres,
        )
        .await
        .expect("a database");
        let service = services::find(&database, &service.id)
            .await
            .expect("query")
            .expect("there");

        let told = said(&database, &service).await.expect("said");
        for here in [true, false] {
            let edge = for_name(&told, "orders.example.com", here);
            assert!(!edge.upstreams.is_empty(), "{edge:?}");
            assert_eq!(answer(edge), Answer::Held, "here: {here}");
        }
    }

    async fn carried_on_the_route(database: &SqliteDatabase, host: &'static str) -> Option<String> {
        database
            .read(move |connection| {
                connection.query_row(
                    "SELECT \"allowed\" FROM route WHERE \"host\" = ?1",
                    [host],
                    |row| row.get(0),
                )
            })
            .await
            .expect("its route")
    }

    /// This node read its own services' lists off their rows and another
    /// node off its instruction. Its own route carries the instruction's
    /// now, so a list that did not travel would not work here either.
    #[tokio::test]
    async fn this_nodes_own_route_says_who_may_reach_it_as_another_node_is_told() {
        let (database, service) = served_from_two_nodes().await;
        named(&database, &service, 80, "web.example.com").await;
        allowlists::set(
            &database,
            &Door::Service(service.id.clone()),
            &Allowlist::parse("203.0.113.5 office").expect("parsed"),
        )
        .await
        .expect("a list");

        crate::infra::deploy::routing::sync(&database, None, None)
            .await
            .expect("sync");

        let told = said(&database, &service).await.expect("said");
        let theirs = for_name(&told, "web.example.com", false)
            .allowed
            .clone()
            .expect("a list");
        assert_eq!(
            carried_on_the_route(&database, "web.example.com").await,
            Some(theirs.join(","))
        );
        let loaded = routes::load(&database).await.expect("loaded");
        let (_, _, allowed) = loaded
            .routes
            .iter()
            .find(|(host, _, _)| host == "web.example.com")
            .expect("routed");
        assert!(allowed.admits(Some("203.0.113.5".parse().expect("an address"))));
        assert!(!allowed.admits(Some("203.0.113.6".parse().expect("an address"))));
    }

    /// A node too old to read a field made a route without it, and was
    /// never told again: the owner says a thing only when it changes. What
    /// arrived is kept, and a boot makes the route of it again.
    #[tokio::test]
    async fn a_name_held_for_another_node_is_routed_again_from_what_was_kept() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        let payload = serde_json::json!({
            "hostname": "www.site.example",
            "upstreams": ["10.42.0.3:30000"],
            "secret": "relay-secret",
            "redirect_to": "site.example",
            "allowed": ["203.0.113.5"],
            "a_field_from_a_newer_owner": true,
        });
        hold(
            &database,
            &Config::default(),
            &container,
            "nd-owner",
            Arrived::read(payload, "an edge").expect("an instruction"),
        )
        .await
        .expect("held");

        let kept = crate::infra::network::said_kept(&database)
            .await
            .expect("kept");
        assert_eq!(kept.len(), 1);
        assert!(kept[0].1.contains("a_field_from_a_newer_owner"), "{kept:?}");
        assert!(!kept[0].1.contains("relay-secret"), "{kept:?}");

        routes::upsert_for_other(
            &database,
            "www.site.example",
            &Upstream::Proxy(vec![address("10.42.0.3:30000")]),
            None,
        )
        .await
        .expect("what a version that read past the redirect made of it");
        assert_eq!(converge_kept(&database).await, 1);

        let routed = routes::load_all(&database).await.expect("routes");
        assert!(
            routed.contains(&(
                "www.site.example".to_string(),
                Upstream::Redirect("site.example".into())
            )),
            "{routed:?}"
        );
        assert_eq!(
            carried_on_the_route(&database, "www.site.example").await,
            Some("203.0.113.5".to_string())
        );
    }

    /// Held, and not released: the claim is what lets this node answer the
    /// challenge for the certificate its owner orders.
    #[tokio::test]
    async fn a_databases_name_held_for_another_node_keeps_its_claim_and_has_no_route() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let container = Container::new();
        routes::upsert_for_other(
            &database,
            "orders.example.com",
            &Upstream::Proxy(vec![address("10.42.0.3:30000")]),
            None,
        )
        .await
        .expect("the proxy an older version made");

        hold(
            &database,
            &Config::default(),
            &container,
            "nd-owner",
            errand::Edge {
                hostname: "orders.example.com".into(),
                unrouted: true,
                ..edge(&["10.42.0.3:30000"])
            }
            .into(),
        )
        .await
        .expect("held");

        assert_eq!(
            crate::infra::network::claimed_by(&database, "orders.example.com")
                .await
                .expect("query"),
            Some("nd-owner".to_string())
        );
        assert!(routes::load_all(&database)
            .await
            .expect("routes")
            .iter()
            .all(|(host, _)| host != "orders.example.com"));
    }

    #[test]
    fn a_name_with_nothing_running_behind_it_is_withdrawn_whatever_else_is_said() {
        for said in [
            edge(&[]),
            errand::Edge {
                redirect_to: Some("www.site.example".into()),
                ..edge(&[])
            },
            errand::Edge {
                unrouted: true,
                ..edge(&["not an address"])
            },
        ] {
            assert_eq!(answer(&said), Answer::Withdrawn, "{said:?}");
        }
    }

    #[test]
    fn a_redirect_a_store_and_a_plain_name_each_get_their_own_route() {
        let up = "10.42.0.3:30000";
        assert_eq!(
            answer(&edge(&[up])),
            Answer::Route(Upstream::Proxy(vec![address(up)]))
        );
        assert_eq!(
            answer(&errand::Edge {
                redirect_to: Some("www.site.example".into()),
                ..edge(&[up])
            }),
            Answer::Route(Upstream::Redirect("www.site.example".into()))
        );
        assert_eq!(
            answer(&errand::Edge {
                s3_public: Some(vec!["10.42.0.3:30002".into()]),
                ..edge(&[up])
            }),
            Answer::Route(Upstream::S3 {
                api: vec![address(up)],
                public: vec![address("10.42.0.3:30002")],
            })
        );
    }

    /// An edge terminates TLS and proxies HTTP, and a request forwarded to
    /// a database arrives as a startup packet whose length is the ASCII of
    /// `GET `. This node stopped routing its own databases' names and went
    /// on telling other nodes to route them.
    #[test]
    fn a_databases_name_is_held_and_sent_nowhere() {
        assert_eq!(
            answer(&errand::Edge {
                unrouted: true,
                ..edge(&["10.42.0.3:30000"])
            }),
            Answer::Held
        );
    }
}
