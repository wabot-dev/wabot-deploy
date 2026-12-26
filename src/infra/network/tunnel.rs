//! The overlay: one WireGuard interface, carried by the kernel.
//!
//! ## Why the kernel, against what was planned
//!
//! `docs/network.md` argued for `boringtun` on the grounds that
//! requiring a kernel module reopens the class of failure Alpine keeps
//! surfacing. The spike said otherwise, on both nodes: the `wireguard`
//! module is in both kernels and `ip link add type wireguard` creates
//! the interface with no `wireguard-tools` present — while on Alpine
//! `/dev/net/tun`, which userspace WireGuard needs, does **not exist**
//! until `tun` is loaded. Userspace does not avoid a module; it swaps
//! one module for another and adds the entire data path.
//!
//! ## Convergent, like everything else here
//!
//! This asks what the `node` table says the overlay should be and makes
//! the interface match. It does not ask whether it has run before —
//! called at every start, and again whenever a node joins or is
//! enrolled, because both change the answer.
//!
//! **What it must not do is answer that question by rebuilding.**
//! Nothing takes the interface down when this process stops: `wabot0`,
//! its address, its peers and the kernel's live sessions outlive the
//! binary, and so does the port mapping into a container, which is
//! iptables. So while this node is being replaced, packets between two
//! containers on different machines keep moving with nothing running to
//! carry them — and the only thing that can break that is this file.
//!
//! `configure_interface` breaks it: it sets `ReplacePeers`, so the
//! kernel drops every peer along with its session keys and, for a peer
//! this node did not dial, the endpoint it had *learned* from the last
//! handshake. A public node configures no endpoint for a private peer on
//! purpose — see below — so after a restart it holds a peer it cannot
//! send to and a session it cannot read, until the other end notices and
//! starts again.
//!
//! Measured between the two test nodes: every restart of this binary
//! cost the overlay 45–55 seconds of silence — 30 of drain, then up to
//! 25 more before the private node's keepalive rebuilt the session — and
//! `wal_receiver_timeout` is 60, so a database standby on the other
//! machine lost its replication stream on every single deployment. It
//! reconnected by itself twenty seconds later and nothing anywhere
//! recorded that it had happened.
//!
//! So [`needed`] compares first, and a start that changes nothing tells
//! the kernel nothing. A peer that *has* changed is set on its own,
//! which leaves the sessions of the peers either side of it alone.
//!
//! ## Who dials whom
//!
//! A private node sets an endpoint for its authority and a keepalive; a
//! public node sets neither for a private peer. That asymmetry is the
//! whole reason this works behind NAT: the private node opens the UDP
//! session outbound, the keepalive holds the translation open, and the
//! public node learns where to answer from the handshake that arrives.
//! Configuring an endpoint on the public side would be guessing an
//! address the NAT owns.

use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;

use defguard_wireguard_rs::{host::Host, key::Key, net::IpAddrMask, peer::Peer};
#[cfg(target_os = "linux")]
use defguard_wireguard_rs::{InterfaceConfiguration, Kernel, WGApi, WireguardInterfaceApi};
use wabot::sqlite::SqliteDatabase;

use super::{keys, NetworkError, NetworkResult, Node};
use crate::infra::config::Config;

/// What the interface is called.
///
/// Not `wg0`: that is what everything else on a machine also picks, and
/// a node that quietly took over somebody's existing tunnel would be
/// the worst possible way to find that out.
pub const INTERFACE: &str = "wabot0";

/// The port WireGuard listens on, when the config does not say.
pub const DEFAULT_PORT: u16 = 51820;

/// How often a node behind NAT reminds the translation it is still
/// there. WireGuard's own recommendation, and comfortably under the
/// shortest UDP timeout worth worrying about.
const KEEPALIVE: u16 = 25;

/// How old a handshake may be on a tunnel that is working, where age means
/// anything at all.
///
/// WireGuard's own `REJECT_AFTER_TIME`. A keepalive guarantees a packet
/// every 25 seconds, the sender starts a new handshake 120 seconds into a
/// session, and the keys are thrown away at 180 — so past this a tunnel
/// with a keepalive has no keys, whatever the other end is doing.
pub const STALE_AFTER: u64 = 180;

/// Bring the overlay to what the `node` table says it should be.
///
/// `Ok(None)` when this node is not on an overlay at all — no address
/// or no key — which is every node that has neither joined anything nor
/// enrolled anybody. Doing nothing is the whole of the right behaviour
/// there: an interface for a network of one is a network interface
/// nothing will ever send a packet to.
pub async fn ensure(database: &SqliteDatabase, config: &Config) -> NetworkResult<Option<Overlay>> {
    let ensured = converge(database, config, &BTreeSet::new()).await?;
    // The case the module note is about, and worth a line: somebody
    // reading a deployment's journal should be able to see that the
    // overlay was left alone rather than infer it from silence. Here and
    // not in `converge`, which the repair loop calls every thirty seconds.
    if let Some((_, Outcome::Nothing)) = &ensured {
        tracing::info!("the overlay interface already matches");
    }
    Ok(ensured.map(|(overlay, _)| overlay))
}

/// [`ensure`], stepping past the address the kernel holds for each peer
/// named in `away` when its name has another.
///
/// For the repair loop: a dialled peer whose path died is tried at the
/// next address its name resolves to — an `AAAA` on a machine whose IPv6
/// is broken is the case — while every other peer keeps the address it
/// has, so a name whose answers come back in a different order does not
/// move a tunnel that works.
pub async fn converge(
    database: &SqliteDatabase,
    config: &Config,
    away: &BTreeSet<String>,
) -> NetworkResult<Option<(Overlay, Outcome)>> {
    // One at a time. The census, an edge errand and the repair loop all
    // call this, and two read-compare-write passes interleaved can each
    // undo what the other just wrote.
    let _one = ENSURING
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;

    let Some(me) = super::me(database).await? else {
        return Ok(None);
    };
    let (Some(address), Some(private)) = (me.overlay_ip.clone(), keys::private_key(database).await)
    else {
        return Ok(None);
    };

    let port = super::port::own(database, config).await;
    let steer = Steer {
        held: endpoints_held(),
        away: away.clone(),
    };
    let peers = peers(database, config, &me, &steer).await?;
    let overlay = Overlay {
        // With the mask, because that is what the interface carries and
        // what somebody comparing it against `ip addr` will see.
        address: interface_address(&address),
        port,
        peers: peers.len(),
    };

    // Everything above is a database read and could not fail on the
    // machine. Everything below touches the kernel, and on a node where
    // that is refused the rest of the node must keep working — the
    // console is where somebody goes to find out why.
    match apply(&address, &private, port, peers) {
        Ok(outcome) => Ok(Some((overlay, outcome))),
        Err(error) => Err(NetworkError::Refused(error)),
    }
}

static ENSURING: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();

/// What a pass told the kernel.
// Only Linux has a kernel to tell, so elsewhere only `Nothing` is named.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Nothing,
    Peers,
    Rebuilt,
}

/// What the kernel already holds, and which peers to step past.
#[derive(Debug, Default)]
struct Steer {
    /// The endpoint the kernel has for each peer, by public key.
    held: BTreeMap<String, SocketAddr>,
    away: BTreeSet<String>,
}

/// Where the kernel is sending each peer's packets now, by public key.
///
/// Empty under a test, which must not read the machine it runs on: as root
/// on the VM node this would be the node's own interface.
fn endpoints_held() -> BTreeMap<String, SocketAddr> {
    if cfg!(test) {
        return BTreeMap::new();
    }
    observed()
        .map(|interface| {
            interface
                .peers
                .into_iter()
                .filter_map(|peer| Some((peer.public_key, peer.endpoint?.parse().ok()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// What came up, for a caller that has to report it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overlay {
    pub address: String,
    pub port: u16,
    pub peers: usize,
}

/// Every other node this one shares an overlay with.
///
/// A node with no key or no address is one that has not finished
/// joining. It is skipped rather than refused: the row is legitimate,
/// it is simply not something WireGuard can be told about yet.
async fn peers(
    database: &SqliteDatabase,
    config: &Config,
    me: &Node,
    steer: &Steer,
) -> NetworkResult<Vec<Peer>> {
    let mut peers = Vec::new();
    // Read once for the whole list rather than per peer: this runs at
    // every change, and one of the two is a walk of the kernel's
    // interfaces.
    let lan = super::lan::of_every_node(database).await?;
    let mine = super::lan::held();
    let ports = super::port::of_every_node(database).await?;

    for node in super::all(database).await? {
        if node.id == me.id {
            continue;
        }
        let (Some(public_key), Some(address)) = (&node.public_key, &node.overlay_ip) else {
            continue;
        };
        let (Ok(key), Ok(allowed)) = (
            Key::try_from(public_key.as_str()),
            format!("{address}/32").parse::<IpAddrMask>(),
        ) else {
            tracing::warn!(node = %node.id, "skipping a peer whose key or address will not parse");
            continue;
        };

        let mut peer = Peer::new(key);
        // One address per peer, not the whole subnet. AllowedIPs is
        // WireGuard's authorisation as well as its routing table: a
        // peer allowed the whole `/16` could send a packet claiming to
        // be any node on the overlay, and the kernel would accept it.
        peer.allowed_ips = vec![allowed];

        // **Nought, said out loud, rather than nothing.** `None` here is
        // the same *intent* as zero — `holds` was taught that once — but
        // it is not the same *instruction*: `configure_peer` writes the
        // attributes the peer carries, so a field left unset asks the
        // kernel to keep whatever it already holds. A peer configured
        // with a keepalive by an older version therefore kept it for
        // ever, read as different at every start, and was reconfigured at
        // every start — measured on the public test node, which had
        // `keepalive 25s` on a private peer no version of this code can
        // still ask for, and logged "the overlay's peers changed" on every
        // restart it ever did.
        peer.persistent_keepalive_interval = Some(0);

        // **At the port that node said**, and this node's own configured
        // port only for a node that has never said, which is an older one.
        // Never this node's *moved* port: that is where this node listens,
        // and says nothing about anybody else.
        let port = ports.get(&node.id).copied().unwrap_or(config.overlay.port);

        // Only towards a node this one can dial. See the module docs:
        // the other direction is learned from the handshake.
        let held = steer.held.get(public_key);
        let away = steer.away.contains(public_key);
        if let Some(endpoint) = overlay_endpoint(&node, port, held, away).await {
            peer.endpoint = Some(endpoint);
            peer.persistent_keepalive_interval = Some(KEEPALIVE);
        } else if let Some(address) = lan_endpoint(&node, &lan, &mine) {
            // **A private peer on this machine's own network.** Neither
            // side has an endpoint — that is set only for a public node —
            // so on the internet this pair has no path and never will.
            // On a LAN they are one hop apart and the only thing missing
            // was knowing it.
            //
            // **And no keepalive.** The keepalive follows the NAT, not the
            // dialling: there is no translation to hold open here, and its
            // absence is what makes a wrong guess *silent*. Two sites that
            // both number from `192.168.1.0/24` will point at each other's
            // addresses; with no keepalive and no traffic, nothing is sent
            // at all, and what somebody sees is a peer that has never
            // shaken hands.
            peer.endpoint = Some(SocketAddr::new(address.into(), port));
        }
        peers.push(peer);
    }

    Ok(peers)
}

/// A peer's address on a network this machine is also on.
///
/// Only when that peer has no endpoint: a public one is dialled at the
/// name it advertises, and preferring the LAN would break a path that
/// works for a guess nothing local can check. `lan::candidate` is where
/// the judgement lives, and it refuses the three cases that would make
/// this worse than doing nothing.
fn lan_endpoint(
    node: &Node,
    lan: &std::collections::BTreeMap<String, Vec<std::net::Ipv4Addr>>,
    mine: &[super::lan::Held],
) -> Option<std::net::Ipv4Addr> {
    super::lan::candidate(lan.get(&node.id)?, mine)
}

/// Where to send this peer's packets, if anywhere.
///
/// The host comes from the control-plane endpoint and the port from what
/// that node said it listens on, because they are different ports on the
/// same machine — the console answers TCP 443, WireGuard answers UDP 51820
/// or wherever it moved. Resolved here rather than stored, so a node whose
/// address changes is reached at the new one on the next pass without
/// anybody editing a row.
async fn overlay_endpoint(
    node: &Node,
    port: u16,
    held: Option<&SocketAddr>,
    away: bool,
) -> Option<SocketAddr> {
    let endpoint = node.endpoint.as_deref()?;
    // `host:port`, and the port is the control plane's — dropped.
    let host = endpoint.rsplit_once(':').map(|(host, _)| host)?;

    match tokio::net::lookup_host((host, port)).await {
        Ok(addresses) => {
            resolved(&node.id, None);
            choose(&addresses.collect::<Vec<_>>(), held, away)
        }
        Err(error) => {
            // Not fatal: the peer is configured without an endpoint and
            // the tunnel still comes up if *it* dials us. A node whose
            // DNS is briefly broken should not take the overlay down.
            resolved(&node.id, Some(&error));
            None
        }
    }
}

/// Which of a name's addresses to dial.
///
/// The one the kernel already holds while the name still gives it, so a
/// resolver that answers in a different order each time does not move a
/// tunnel that works; the one after it when the repair loop says that one
/// is dead; the first otherwise, which is the address that moved.
fn choose(addresses: &[SocketAddr], held: Option<&SocketAddr>, away: bool) -> Option<SocketAddr> {
    let mut unique: Vec<SocketAddr> = Vec::new();
    for address in addresses {
        if !unique.contains(address) {
            unique.push(*address);
        }
    }
    match held.and_then(|held| unique.iter().position(|address| address == held)) {
        Some(at) if away => unique.get((at + 1) % unique.len()).copied(),
        Some(at) => unique.get(at).copied(),
        None => unique.first().copied(),
    }
}

/// Say a name stopped resolving once, and that it came back once.
///
/// The repair loop resolves every dialled name every thirty seconds, so a
/// warning per pass would bury the journal under one fact — and node-0
/// holds a node whose name resolves nowhere at all.
fn resolved(node: &str, error: Option<&std::io::Error>) {
    static FAILING: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
    let Ok(mut failing) = FAILING.lock() else {
        return;
    };
    match error {
        Some(error) if failing.insert(node.to_string()) => {
            tracing::warn!(%error, node, "could not resolve a peer's address")
        }
        Some(error) => tracing::debug!(%error, node, "still cannot resolve a peer's address"),
        None if failing.remove(node) => tracing::info!(node, "a peer's address resolves again"),
        None => {}
    }
}

/// The address the interface carries.
///
/// The whole subnet's mask on this node's own address, not a `/32`:
/// that is what puts a route to every other overlay address through
/// this interface. With a `/32` the kernel would have an address and no
/// way to reach anybody using it.
fn interface_address(address: &str) -> String {
    format!("{address}/{}", super::overlay::PREFIX_LENGTH)
}

/// What the kernel has to be told, given what it already holds.
///
/// Pure, and above the Linux line, because this is the whole of the
/// decision the module note is about: the netlink calls below are three
/// lines each and this is the part that can be wrong.
// Above the Linux line, so a machine that is not a node still compiles
// and still runs the tests for it — and on that machine `apply` is not
// there to call it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, PartialEq)]
enum Change {
    /// The interface already says this. Telling it again is what used to
    /// cost a database standby its replication stream on every restart.
    Nothing,
    /// These peers differ and these are no longer wanted. One call each,
    /// so a node joining does not disturb the sessions of the peers that
    /// were already there.
    Peers { set: Vec<Peer>, gone: Vec<Key> },
    /// The interface itself is wrong — a different key or a different
    /// port, which is this node's own identity on the overlay and not
    /// something that changes without somebody meaning it. Everything is
    /// rebuilt, sessions included, because there is nothing to preserve:
    /// a peer's session is derived from the key that just changed.
    ///
    /// It carries **why**. This is the one branch that costs a database
    /// standby on another machine its replication stream, and the first
    /// version of this decided it silently — so the node did the
    /// expensive thing on every start and the journal said only that an
    /// interface had been configured, which it says either way.
    Everything(&'static str),
}

/// Compare what the rows want against what the kernel reports.
///
/// `None` for the host is an interface that could not be read, which is
/// an interface that has not been configured — the full path covers it.
// Above the Linux line, so a machine that is not a node still compiles
// and still runs the tests for it — and on that machine `apply` is not
// there to call it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn needed(
    host: Option<&Host>,
    private: &str,
    port: u16,
    wanted: &[Peer],
    heard: &BTreeSet<String>,
) -> Change {
    let Some(host) = host else {
        return Change::Everything("the interface could not be read");
    };
    // The parse failing means the stored key is not a key, and the only
    // thing that reports that usefully is the configure below trying it.
    let Ok(private) = Key::try_from(private) else {
        return Change::Everything("the stored private key is not a key");
    };
    if host.listen_port != port {
        return Change::Everything("a different listen port");
    }
    match &host.private_key {
        // Compared as public halves, never as the stored bytes.
        //
        // WireGuard **clamps** a private key when it takes it — `[0] &=
        // 248` and the top two bits of `[31]` — and `Key::generate` does
        // not, so what reads back differs from what the database holds by
        // up to three bits on every node that ever existed. The first
        // version of this compared the bytes, concluded the interface
        // belonged to somebody else and rebuilt it at every start: the
        // precise failure the comparison was added to prevent,
        // reintroduced by the comparison, and invisible until a node said
        // `reason="a different private key" keyed=true`.
        //
        // The clamp happens inside the curve multiplication anyway, so
        // both forms have the same public half. Which is also the honest
        // question — whether this is the same identity, not whether two
        // encodings match.
        Some(held) if held.public_key() != private.public_key() => {
            return Change::Everything("a different key")
        }
        Some(_) => {}
        // The read did not come back with one, which is not the same as a
        // key that differs and must not be treated as it: one is a node
        // whose identity changed, the other is the kernel — or the crate
        // reading it — declining to hand a private key back.
        //
        // A **completed handshake proves the key** anyway, and proves it
        // better than comparing bytes: the peer on the other side did it
        // against this node's public half, so an interface somebody has
        // spoken to is carrying the key the rows say it holds. Only when
        // every configured peer has never once answered is there reason to
        // suspect the interface itself — and then there is no session left
        // to lose by rebuilding it.
        None if !host.peers.is_empty()
            && host
                .peers
                .values()
                .all(|peer| peer.last_handshake.is_none()) =>
        {
            return Change::Everything("no peer has ever completed a handshake")
        }
        None => {}
    }

    let set: Vec<Peer> = wanted
        .iter()
        .filter(|peer| match host.peers.get(&peer.public_key) {
            // A peer the kernel does not have at all, which is the
            // ordinary case on a first start and the one worth saying:
            // "changed" for a peer that was never there reads as drift
            // when it is arrival.
            None => {
                tracing::info!(peer = %peer.public_key, "this peer is not on the interface");
                true
            }
            Some(held) => {
                match difference(held, peer, heard.contains(&peer.public_key.to_string())) {
                    None => false,
                    Some(field) => {
                        tracing::info!(peer = %peer.public_key, field, "this peer differs");
                        true
                    }
                }
            }
        })
        .cloned()
        .collect();
    let gone: Vec<Key> = host
        .peers
        .keys()
        .filter(|key| !wanted.iter().any(|peer| &peer.public_key == *key))
        .cloned()
        .collect();

    match set.is_empty() && gone.is_empty() {
        true => Change::Nothing,
        false => Change::Peers { set, gone },
    }
}

/// Which field of the kernel's peer does not say what this node wants,
/// if any.
///
/// A name rather than a `bool`, because every time this was wrong the
/// only evidence was a restart claiming the overlay had moved. The caller
/// logs what comes back.
///
/// Only the fields this node writes. The handshake and the counters are
/// the kernel's answer to a different question, and an endpoint this node
/// deliberately left unset is one it *learned* — comparing that against
/// `None` would call every working peer wrong and rebuild it, which is
/// the bug this function exists to avoid.
// Above the Linux line, so a machine that is not a node still compiles
// and still runs the tests for it — and on that machine `apply` is not
// there to call it.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn difference(existing: &Peer, wanted: &Peer, heard: bool) -> Option<&'static str> {
    let allowed = |peer: &Peer| {
        let mut ips: Vec<String> = peer.allowed_ips.iter().map(ToString::to_string).collect();
        ips.sort();
        ips
    };
    // Nought and nothing are the same keepalive. WireGuard reads zero as
    // off and the kernel hands `0` back for a peer that was configured
    // without one, so comparing the options directly called every peer on
    // a public node different at every start — which cost a netlink write
    // that was not needed and, more to the point, made "already matches"
    // a line that never printed.
    let keepalive = |peer: &Peer| peer.persistent_keepalive_interval.unwrap_or(0);

    let keepalive_moved = keepalive(existing) != keepalive(wanted);

    // **Which field, said out loud.** This function has been taught three
    // times — a clamped private key, a keepalive of nought, and a
    // keepalive the kernel will not let go of — and every one of them cost
    // a node run to find, because all a restart said was that something
    // had moved. A `bool` cannot name the thing it decided.
    if allowed(existing) != allowed(wanted) {
        return Some("allowed addresses");
    }
    if keepalive_moved {
        return Some("keepalive");
    }
    // **Where a peer was just heard from is where it is.** WireGuard moves
    // a peer's endpoint to the source of every packet it authenticates, so
    // an endpoint the kernel holds for a peer that has sent something
    // lately is a fact, and the one this node would write is a guess from a
    // name. Writing the guess over the fact was done every thirty seconds
    // on node-0 for a node whose name resolved to `192.168.1.102`: each
    // pass aimed its packets at somebody else's network until that node
    // next sent one, and the edge answered 502 for a copy that was up
    // (2026-12-25). A peer that has gone quiet is dialled where its name
    // says, which is how one that moved is followed.
    if let Some(endpoint) = wanted.endpoint {
        let roamed = heard && existing.endpoint.is_some();
        if existing.endpoint != Some(endpoint) && !roamed {
            return Some("endpoint");
        }
    }
    None
}

/// How long ago a peer may last have been heard from for the endpoint the
/// kernel holds to be taken as its own. Just under the repair loop's
/// thirty seconds, so one whole pass with nothing received is what sends
/// this node back to the name, and over the twenty-five of a keepalive,
/// so a tunnel that only idles is never one.
const HEARD_WITHIN: u64 = 28;

/// What each peer had sent when it was last seen to have sent more.
///
/// The kernel says how many bytes a peer has sent and not when, so the
/// when is kept here: the time of the pass that first saw the count grow.
/// In memory, because it is this process's own observation of a counter
/// that is the kernel's, and a restart costs it one pass.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Debug, Default)]
struct Hearing {
    seen: BTreeMap<String, (u64, u64)>,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Hearing {
    /// The peers heard from lately, by public key. `now` is in seconds.
    ///
    /// A peer met for the first time is taken at its handshake's word for
    /// one pass: a node that has just restarted would otherwise write its
    /// guess over every endpoint the kernel kept for it.
    fn lately(&mut self, host: &Host, now: u64) -> BTreeSet<String> {
        let mut heard = BTreeSet::new();
        let mut seen = BTreeMap::new();
        for (key, peer) in &host.peers {
            let key = key.to_string();
            let at = match self.seen.get(&key) {
                Some((received, at)) if *received == peer.rx_bytes => *at,
                Some((received, _)) if *received < peer.rx_bytes => now,
                Some(_) => 0,
                None => {
                    let shaken = peer
                        .last_handshake
                        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|since| since.as_secs())
                        .filter(|at| *at > 0);
                    match shaken {
                        Some(at) if now.saturating_sub(at) <= STALE_AFTER => now,
                        _ => 0,
                    }
                }
            };
            if now.saturating_sub(at) <= HEARD_WITHIN {
                heard.insert(key.clone());
            }
            seen.insert(key, (peer.rx_bytes, at));
        }
        self.seen = seen;
        heard
    }
}

#[cfg(target_os = "linux")]
static HEARING: std::sync::Mutex<Hearing> = std::sync::Mutex::new(Hearing {
    seen: BTreeMap::new(),
});

/// The address a name gave when every one it gave is private and none is
/// on a network this machine is also on: a peer dialled there is dialled
/// nowhere, and is reached only where it calls from. For `doctor`.
pub fn dialled_nowhere(
    resolved: &[std::net::IpAddr],
    mine: &[super::lan::Held],
) -> Option<std::net::IpAddr> {
    let first = *resolved.first()?;
    let nowhere = resolved.iter().all(|address| {
        super::is_private_address(&address.to_string())
            && match address {
                std::net::IpAddr::V4(address) => super::lan::candidate(&[*address], mine).is_none(),
                std::net::IpAddr::V6(_) => true,
            }
    });
    nowhere.then_some(first)
}

/// The part that talks to the kernel.
///
/// Separated for two reasons. Everything above it is async and this is
/// not — the netlink calls block, and they are short enough that a
/// `spawn_blocking` around each would cost more than it saves. And this
/// is the half that only exists on Linux, so everything worth testing
/// on a developer's machine is above the line rather than below it.
///
/// A test never crosses it. Tests reach here through a join or a roster
/// they made up, and as root on Linux — the suite runs that way on the VM
/// node — this would hand the node's `wabot0` a test's key, address and
/// peers. On a node that is on an overlay, that is the node falling off
/// it until something calls this again. It happened on the VM on
/// 2026-11-14, where the only damage was a peer `doctor` could not
/// explain.
#[cfg(target_os = "linux")]
fn apply(address: &str, private: &str, port: u16, peers: Vec<Peer>) -> Result<Outcome, String> {
    if cfg!(test) {
        return Err("a test does not touch the kernel".into());
    }
    let mut api = WGApi::<Kernel>::new(INTERFACE)
        .map_err(|error| format!("could not open netlink: {error}"))?;

    // Creating an interface that is already there is the normal case —
    // this runs at every start — so an error here is only interesting
    // if the interface did not end up existing, which the configure
    // below reports.
    if let Err(error) = api.create_interface() {
        tracing::debug!(%error, "the overlay interface was already there");
    }

    let wanted = interface_address(address)
        .parse::<IpAddrMask>()
        .map_err(|error| format!("{address} is not an address: {error}"))?;

    // Read before writing. An interface that cannot be read is one that
    // is not configured, and `needed` reads that as "everything".
    let host = api.read_interface_data().ok();

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default();
    let heard = match (&host, HEARING.lock()) {
        (Some(host), Ok(mut hearing)) => hearing.lately(host, now),
        _ => BTreeSet::new(),
    };

    let outcome = match needed(host.as_ref(), private, port, &peers, &heard) {
        Change::Everything(reason) => {
            // At `info`, once per start: whether a deployment costs the
            // overlay a minute of silence now depends on this line.
            tracing::info!(
                reason,
                port = host.as_ref().map(|host| host.listen_port),
                keyed = host.as_ref().map(|host| host.private_key.is_some()),
                "rebuilding the overlay interface"
            );
            return api
                .configure_interface(&InterfaceConfiguration {
                    name: INTERFACE.to_string(),
                    prvkey: private.to_string(),
                    addresses: vec![wanted],
                    port,
                    peers,
                    mtu: None,
                    fwmark: None,
                })
                .map(|()| Outcome::Rebuilt)
                .map_err(|error| format!("could not configure {INTERFACE}: {error}"));
        }
        Change::Peers { set, gone } => {
            for peer in &set {
                api.configure_peer(peer)
                    .map_err(|error| format!("could not configure a peer: {error}"))?;
            }
            for key in &gone {
                api.remove_peer(key)
                    .map_err(|error| format!("could not remove a peer: {error}"))?;
            }
            tracing::info!(
                set = set.len(),
                removed = gone.len(),
                "the overlay's peers changed"
            );
            Outcome::Peers
        }
        Change::Nothing => Outcome::Nothing,
    };

    // Whatever the peers needed, and last rather than first: the address
    // is the one part of this the kernel cannot be asked about — `Host`
    // carries WireGuard's own state and an interface address is not part
    // of it — so it is written rather than compared. netlink *replaces*
    // it instead of adding a second one, which is why doing this on every
    // start is not the thing the module note warns about.
    api.assign_address(&wanted)
        .map(|()| outcome)
        .map_err(|error| format!("could not address {INTERFACE}: {error}"))
}

/// Drop these peers, so the next [`converge`] adds them back with no
/// endpoint.
///
/// WireGuard has no other way to clear an endpoint it learned, and no
/// other way to forget the last timestamp it accepted from a key — which is
/// the only cure for a dialler whose clock went back. Only ever asked for a
/// peer whose session is already gone.
#[cfg(target_os = "linux")]
pub fn forget(public_keys: &[String]) -> Result<(), String> {
    if cfg!(test) {
        return Err("a test does not touch the kernel".into());
    }
    let api = WGApi::<Kernel>::new(INTERFACE)
        .map_err(|error| format!("could not open netlink: {error}"))?;
    for public_key in public_keys {
        let key = Key::try_from(public_key.as_str())
            .map_err(|error| format!("{public_key} is not a key: {error}"))?;
        api.remove_peer(&key)
            .map_err(|error| format!("could not remove a peer: {error}"))?;
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn forget(_public_keys: &[String]) -> Result<(), String> {
    Err("the overlay needs a Linux kernel".into())
}

/// The product is a Linux daemon. These exist so the crate still
/// builds — and its tests still run — on whatever machine it is being
/// written on, which is the same reason `install::restrict` has a
/// second body. A node that reaches these has no kernel to ask.
#[cfg(not(target_os = "linux"))]
fn apply(_address: &str, _private: &str, _port: u16, _peers: Vec<Peer>) -> Result<Outcome, String> {
    Err("the overlay needs a Linux kernel".into())
}

#[cfg(not(target_os = "linux"))]
pub fn observed() -> Result<Interface, String> {
    Err("the overlay needs a Linux kernel".into())
}

/// What the interface is actually doing, read back from the kernel.
///
/// Read rather than remembered. The point of reporting an overlay is to
/// say whether packets are moving, and the only thing that knows is the
/// kernel — a struct this process filled in at startup would report
/// what it asked for, which is the question nobody has.
#[cfg(target_os = "linux")]
pub fn observed() -> Result<Interface, String> {
    let api = WGApi::<Kernel>::new(INTERFACE)
        .map_err(|error| format!("could not open netlink: {error}"))?;
    let host = api
        .read_interface_data()
        .map_err(|error| format!("could not read {INTERFACE}: {error}"))?;

    let port = host.listen_port;
    let mut seen: Vec<Handshake> = host
        .peers
        .into_values()
        .map(|peer| Handshake {
            public_key: peer.public_key.to_string(),
            endpoint: peer.endpoint.map(|address| address.to_string()),
            last_handshake: peer
                .last_handshake
                .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_secs())
                .filter(|seconds| *seconds > 0),
            tx_bytes: peer.tx_bytes,
            rx_bytes: peer.rx_bytes,
            keepalive: peer.persistent_keepalive_interval.unwrap_or(0),
            allowed_ips: {
                let mut ips: Vec<String> =
                    peer.allowed_ips.iter().map(ToString::to_string).collect();
                ips.sort();
                ips
            },
        })
        .collect();
    seen.sort_by(|a, b| a.public_key.cmp(&b.public_key));
    Ok(Interface { port, peers: seen })
}

/// The interface as the kernel has it: what it listens on, and who it
/// has heard from.
///
/// The port comes back with the peers because it is the same read and
/// the same question. `doctor` printed it from the configuration file,
/// under a comment promising this — so a node whose file said one thing
/// and whose kernel did another reported the file, which is the one
/// answer nobody needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Interface {
    pub port: u16,
    pub peers: Vec<Handshake>,
}

/// One peer, as the kernel sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handshake {
    pub public_key: String,
    /// Where packets are going, which for a peer this node did not dial
    /// is where its handshake came *from*.
    pub endpoint: Option<String>,
    /// Unix seconds. `None` means no handshake has ever completed —
    /// the peer is configured and has never been heard from, which is
    /// the failure an operator most needs to tell apart from working.
    pub last_handshake: Option<u64>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    /// What the kernel holds, with nought meaning off — the two spellings
    /// `holds` had to be taught are the same thing.
    ///
    /// Printed because it is **the field that decides whether a
    /// deployment costs the overlay anything**, and it has already cost
    /// two node runs: a peer that reads as different at every start is
    /// reconfigured at every start, and nothing said which field it was.
    /// `doctor` exists to be pasted into an issue.
    pub keepalive: u16,
    /// What this peer is authorised to claim. One `/32` per node, and a
    /// peer holding more than that is the one thing here that is a
    /// security answer rather than a routing one.
    pub allowed_ips: Vec<String>,
}

impl Handshake {
    /// Whether this peer has ever answered.
    pub fn live(&self) -> bool {
        self.last_handshake.is_some()
    }
}

/// A node's row and the kernel's peer for it, put together.
///
/// **Nothing joined these two before.** `doctor` printed the kernel's
/// peers by public key and the database's rows by id and address, and
/// never said which was which — so a row with no peer, or a peer no row
/// explains, read as silence. This is the derivation all three readers
/// want, written once because three copies of a rule is how one goes
/// stale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub node_id: String,
    pub name: String,
    pub path: Path,
}

/// What is actually happening between this node and another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Path {
    /// Packets move: a handshake completed this long ago, at this address.
    ///
    /// Or nothing has needed to: a pair with no keepalive on either side —
    /// two nodes on one LAN — may be quiet for hours with nothing wrong.
    Session { ago: u64, at: Option<String> },
    /// A tunnel with a keepalive whose last handshake is older than
    /// [`STALE_AFTER`]: it has no keys, so nothing crosses it.
    ///
    /// **It used to read as a session.** node-0 held node-l1 like this for
    /// 94 minutes on 2026-11-23, its page said "Quiet" and nothing raised a
    /// concern, because a handshake of any age was a `Session`.
    Stale { ago: u64, at: Option<String> },
    /// This node set an endpoint and has never been answered. A fault: we
    /// think we can reach it, and cannot.
    Dialling { at: String },
    /// No endpoint here, and nothing yet — but that node can dial this
    /// one, which is the asymmetry the whole design rests on. Not a fault.
    Waiting,
    /// Neither side can dial the other and nothing has ever arrived: two
    /// private nodes, not on one network. **Named rather than counted**,
    /// because it is geometry and not a failure — and because unnamed it
    /// looks exactly like something broken.
    Nowhere,
    /// A key on the interface that no row explains.
    Unexplained { public_key: String },
    /// A row with no key or no address: a node part-way through joining,
    /// which `peers` skips.
    NotOnTheOverlay,
}

/// Cross what the kernel has with what the rows say.
///
/// Pure, and above the Linux line on purpose: `doctor`, the attention card
/// and the node's page all want this answer, and a test wants it on any
/// machine.
///
/// `me` decides the one distinction that matters. A **public** node
/// holding a private peer with no endpoint and no handshake is healthy —
/// that peer dials in, and this side is right to wait. A **private** node
/// in the same position has no path at all, which is the state the
/// operator has agreed to live with and the one that must not look like a
/// fault.
///
/// `held` is this machine's own addresses, which say whether a handshake's
/// age means anything — see [`judged_by_age`].
pub fn pair(
    me: &Node,
    nodes: &[Node],
    interface: &Interface,
    held: &[super::lan::Held],
) -> Vec<Paired> {
    let mut paired = Vec::new();
    let mut explained: Vec<String> = Vec::new();

    for node in nodes.iter().filter(|node| !node.is_self) {
        let (Some(key), Some(_)) = (&node.public_key, &node.overlay_ip) else {
            paired.push(Paired {
                node_id: node.id.clone(),
                name: node.name.clone(),
                path: Path::NotOnTheOverlay,
            });
            continue;
        };
        explained.push(key.clone());

        let seen = interface.peers.iter().find(|peer| &peer.public_key == key);

        // **An endpoint with no handshake is one this node configured.**
        // The kernel sets a peer's endpoint from configuration or from an
        // authenticated packet, and an authenticated packet means a
        // handshake — so the two cases cannot be confused, and nothing has
        // to be asked about what this node *intended*. That is what keeps
        // this cheap enough for a page render: one netlink read.
        let path = match seen {
            Some(peer) if peer.live() => {
                let ago = now_seconds().saturating_sub(peer.last_handshake.unwrap_or_default());
                let at = peer.endpoint.clone();
                match ago > STALE_AFTER && judged_by_age(peer, held) {
                    true => Path::Stale { ago, at },
                    false => Path::Session { ago, at },
                }
            }
            Some(peer) if peer.endpoint.is_some() => Path::Dialling {
                at: peer.endpoint.clone().unwrap_or_default(),
            },
            // Nothing to dial. Whether that is healthy depends on which
            // of the two can dial at all.
            _ => match me.endpoint.is_some() {
                true => Path::Waiting,
                false => Path::Nowhere,
            },
        };
        paired.push(Paired {
            node_id: node.id.clone(),
            name: node.name.clone(),
            path,
        });
    }

    for peer in &interface.peers {
        if !explained.contains(&peer.public_key) {
            paired.push(Paired {
                node_id: String::new(),
                name: String::new(),
                path: Path::Unexplained {
                    public_key: peer.public_key.clone(),
                },
            });
        }
    }
    paired
}

/// Whether this peer's handshake has to be fresh while the tunnel works.
///
/// It does when either side sends a keepalive. This side's is in the
/// kernel. The other side's is not, and it is read off where its packets
/// came from: an endpoint this node did not configure is one it learned,
/// and a learned endpoint off this machine's own networks came across the
/// internet — which no node dials without a keepalive, because there is a
/// translation to hold open. A pair on one LAN sends none, and is judged
/// only by never having answered.
pub fn judged_by_age(peer: &Handshake, held: &[super::lan::Held]) -> bool {
    if peer.keepalive > 0 {
        return true;
    }
    let Some(from) = peer
        .endpoint
        .as_deref()
        .and_then(|endpoint| endpoint.parse::<SocketAddr>().ok())
    else {
        return false;
    };
    match from.ip() {
        std::net::IpAddr::V4(address) => super::lan::candidate(&[address], held).is_none(),
        std::net::IpAddr::V6(_) => true,
    }
}

/// What is happening between this node and each of the others, read
/// now: the kernel's peers crossed with the rows.
///
/// The reason is the kernel's own when the interface cannot be read — a
/// machine with no WireGuard has a console to find that out on.
pub async fn paths(database: &SqliteDatabase) -> Result<Vec<Paired>, String> {
    let interface = observed()?;
    let me = crate::infra::network::me(database)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "this node has no row of its own".to_string())?;
    let nodes = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?;
    Ok(pair(&me, &nodes, &interface, &super::lan::held()))
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The comparison for a peer nothing has been heard from, which is
    /// every one a test builds unless it says otherwise.
    fn needed(host: Option<&Host>, private: &str, port: u16, wanted: &[Peer]) -> Change {
        super::needed(host, private, port, wanted, &BTreeSet::new())
    }

    fn difference(existing: &Peer, wanted: &Peer) -> Option<&'static str> {
        super::difference(existing, wanted, false)
    }

    fn at(address: &str) -> SocketAddr {
        address.parse().expect("an address")
    }

    /// node-0 dialled a node whose name resolved to `192.168.1.102`, the
    /// kernel learned where that node really called from, and every
    /// thirty seconds the repair pass wrote the first over the second:
    /// 1022 times in a day, and a 502 from the edge whenever that node
    /// took more than a few seconds to send its next packet (2026-12-25).
    #[test]
    fn where_a_peer_was_just_heard_from_is_not_written_over_with_where_its_name_points() {
        let private = key(1);
        let mut wanted = peer(2, "10.42.0.3/32");
        wanted.endpoint = Some(at("192.168.1.102:51820"));
        wanted.persistent_keepalive_interval = Some(KEEPALIVE);
        let mut roamed = wanted.clone();
        roamed.endpoint = Some(at("203.0.113.39:6170"));
        let host = kernel(&private, DEFAULT_PORT, vec![roamed]);
        let wanted = vec![wanted];
        let heard: BTreeSet<String> = [key(2).to_string()].into_iter().collect();

        assert_eq!(
            super::needed(
                Some(&host),
                &private.to_string(),
                DEFAULT_PORT,
                &wanted,
                &heard
            ),
            Change::Nothing
        );
        assert!(
            matches!(
                needed(Some(&host), &private.to_string(), DEFAULT_PORT, &wanted),
                Change::Peers { ref set, .. } if set.len() == 1
            ),
            "one that has gone quiet is dialled where its name says"
        );
    }

    #[test]
    fn a_peer_never_dialled_anywhere_is_dialled_however_lately_it_spoke() {
        let mut wanted = peer(2, "10.42.0.3/32");
        wanted.endpoint = Some(at("203.0.113.7:51820"));
        let unaimed = peer(2, "10.42.0.3/32");
        assert_eq!(super::difference(&unaimed, &wanted, true), Some("endpoint"));
    }

    fn hearing_of(received: u64, shaken: Option<u64>) -> Host {
        let mut held = peer(2, "10.42.0.3/32");
        held.rx_bytes = received;
        held.last_handshake =
            shaken.map(|at| std::time::UNIX_EPOCH + std::time::Duration::from_secs(at));
        kernel(&key(1), DEFAULT_PORT, vec![held])
    }

    #[test]
    fn a_peer_is_heard_while_it_sends_and_for_no_longer_than_a_pass_after() {
        let mut hearing = Hearing::default();
        let me = key(2).to_string();
        let start = 1_000_000;

        assert!(
            hearing
                .lately(&hearing_of(100, Some(start - 10)), start)
                .contains(&me),
            "met with a fresh handshake, it is taken at its word once"
        );
        assert!(hearing
            .lately(&hearing_of(100, Some(start - 10)), start + 15)
            .contains(&me));
        assert!(
            !hearing
                .lately(&hearing_of(100, Some(start - 10)), start + 30)
                .contains(&me),
            "a whole pass with nothing received"
        );
        assert!(hearing
            .lately(&hearing_of(164, Some(start - 10)), start + 60)
            .contains(&me));
        assert!(
            hearing
                .lately(&hearing_of(164, Some(start - 10)), start + 60 + 25)
                .contains(&me),
            "a keepalive apart is not quiet"
        );
    }

    #[test]
    fn a_peer_that_never_shook_hands_or_whose_count_went_back_is_not_heard() {
        let me = key(2).to_string();
        let start = 1_000_000;
        assert!(!Hearing::default()
            .lately(&hearing_of(0, None), start)
            .contains(&me));
        assert!(
            !Hearing::default()
                .lately(&hearing_of(4096, Some(start - 600)), start)
                .contains(&me),
            "a handshake that is long dead"
        );
        let mut hearing = Hearing::default();
        hearing.lately(&hearing_of(4096, Some(start - 10)), start);
        assert!(
            !hearing
                .lately(&hearing_of(0, None), start + 5)
                .contains(&me),
            "the interface was made again, and has heard nothing yet"
        );
    }

    #[test]
    fn a_name_that_gives_only_a_private_address_off_this_machines_networks_is_nowhere() {
        use crate::infra::network::lan::Held;
        let on = |address: &str, mask: &str| Held {
            address: address.parse().expect("an address"),
            mask: mask.parse().expect("a mask"),
        };
        let resolved = |addresses: &[&str]| -> Vec<std::net::IpAddr> {
            addresses
                .iter()
                .map(|address| address.parse().expect("an address"))
                .collect()
        };
        let a_server = [on("209.50.48.176", "255.255.252.0")];
        let a_sibling = [on("192.168.1.5", "255.255.255.0")];

        assert_eq!(
            dialled_nowhere(&resolved(&["192.168.1.102"]), &a_server),
            Some("192.168.1.102".parse().expect("an address"))
        );
        assert_eq!(
            dialled_nowhere(&resolved(&["192.168.1.102"]), &a_sibling),
            None,
            "on one network with it, that address is where it is"
        );
        assert_eq!(
            dialled_nowhere(&resolved(&["203.0.113.7"]), &a_server),
            None
        );
        assert_eq!(
            dialled_nowhere(&resolved(&["192.168.1.102", "203.0.113.7"]), &a_server),
            None,
            "one address the world can dial is enough"
        );
        assert_eq!(dialled_nowhere(&[], &a_server), None);
    }

    /// A `/32` would give the kernel an address and no route to use it
    /// with — the interface has to carry the subnet for anything to be
    /// reachable through it.
    ///
    /// And a `/24`, not a `/16`: the wider mask claimed a route over
    /// every project bridge on the machine, which are carved out of the
    /// same `10.42.0.0/16`. An overlay address names a node, never a
    /// container.
    #[test]
    fn the_interface_carries_the_subnet_not_one_address() {
        assert_eq!(interface_address("10.42.0.2"), "10.42.0.2/24");
        assert!(interface_address("10.42.0.2").parse::<IpAddrMask>().is_ok());
    }

    /// Two keys and a peer built the way `peers` builds one.
    fn key(seed: u8) -> Key {
        Key::new([seed; 32])
    }

    fn peer(seed: u8, allowed: &str) -> Peer {
        let mut peer = Peer::new(key(seed));
        peer.allowed_ips = vec![allowed.parse().expect("a mask")];
        peer
    }

    fn kernel(private: &Key, port: u16, peers: Vec<Peer>) -> Host {
        let mut host = Host::new(port, private.clone());
        for peer in peers {
            host.peers.insert(peer.public_key.clone(), peer);
        }
        host
    }

    /// The one that cost a replication stream on every deployment.
    ///
    /// Nothing takes the interface down when this process stops, so a
    /// start that finds the kernel already holding what the rows say has
    /// nothing to do — and doing it anyway replaces the peers, drops
    /// their sessions and the endpoints learned from them, and the other
    /// end goes quiet for the best part of a minute.
    #[test]
    fn a_start_that_changes_nothing_tells_the_kernel_nothing() {
        let private = key(1);
        let wanted = vec![peer(2, "10.42.0.4/32")];
        let host = kernel(&private, DEFAULT_PORT, wanted.clone());

        assert_eq!(
            needed(Some(&host), &private.to_string(), DEFAULT_PORT, &wanted),
            Change::Nothing
        );
    }

    /// An endpoint this node did not configure is one the kernel
    /// *learned* from a handshake — the whole of how a public node
    /// answers a private one. Reading that as a difference would rebuild
    /// every working peer at every start, which is the failure this
    /// comparison replaced.
    #[test]
    fn an_endpoint_the_kernel_learned_is_not_a_difference() {
        let private = key(1);
        let wanted = vec![peer(2, "10.42.0.4/32")];

        let mut learned = wanted[0].clone();
        learned.endpoint = Some("203.0.113.7:51820".parse().expect("an address"));
        learned.last_handshake = Some(std::time::UNIX_EPOCH);
        learned.rx_bytes = 4096;
        let host = kernel(&private, DEFAULT_PORT, vec![learned]);

        assert_eq!(
            needed(Some(&host), &private.to_string(), DEFAULT_PORT, &wanted),
            Change::Nothing
        );
    }

    /// The kernel hands back `0` for a peer configured without a
    /// A peer this node does not dial says nought, not nothing.
    ///
    /// `difference` treats the two as one *intent*, and they are — but
    /// they are not one *instruction*: `configure_peer` writes the
    /// attributes the peer carries, so a field left unset asks the kernel
    /// to keep whatever it already holds. A keepalive that should have
    /// gone would then stay for ever.
    #[tokio::test]
    async fn a_peer_this_node_does_not_dial_says_nought_out_loud() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = crate::infra::config::Config::default();
        let me = crate::infra::network::ensure_self(&database, &config)
            .await
            .expect("self");
        // A private node: no endpoint to dial, so no keepalive is wanted.
        crate::infra::network::save(
            &database,
            &Node {
                id: "nd-private00001".into(),
                name: "private".into(),
                kind: crate::infra::network::Kind::Private,
                endpoint: None,
                public_key: Some("tsrC7XtGKfhAE6bkgIPTGZwwPH3RwzSLwokRpc4JCRA=".into()),
                overlay_ip: Some("10.42.0.9".into()),
                is_self: false,
                last_seen_at: None,
                allows: Vec::new(),
                usage: None,
                draining_at: None,
                capacity: None,
                ca_pem: None,
                version: None,
                wanted_version: None,
                update_note: None,
            },
        )
        .await
        .expect("row");

        let wanted = peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers");
        let peer = wanted.first().expect("one peer");
        assert_eq!(peer.persistent_keepalive_interval, Some(0));

        // A keepalive the kernel is still holding is a difference, and
        // the write is what ends it.
        let mut held = peer.clone();
        held.persistent_keepalive_interval = Some(25);
        assert_eq!(difference(&held, peer), Some("keepalive"));

        // And the other direction, which is the one that keeps a NAT
        // open: a peer that should have one and does not.
        let mut wants_one = peer.clone();
        wants_one.persistent_keepalive_interval = Some(KEEPALIVE);
        let mut has_none = peer.clone();
        has_none.persistent_keepalive_interval = Some(0);
        assert_eq!(difference(&has_none, &wants_one), Some("keepalive"));
    }

    /// keepalive, which is what "off" is spelled as down there. Reading
    /// that as a difference from `None` made a public node rewrite every
    /// peer at every start — harmless, and it meant this file's own
    /// "already matches" never printed on the node that most needed it.
    #[test]
    fn a_keepalive_of_nought_is_no_keepalive() {
        let private = key(1);
        let mut reported = peer(2, "10.42.0.4/32");
        reported.persistent_keepalive_interval = Some(0);
        reported.endpoint = Some("203.0.113.7:51820".parse().expect("an address"));
        reported.last_handshake = Some(std::time::UNIX_EPOCH);

        let host = kernel(&private, DEFAULT_PORT, vec![reported]);
        assert_eq!(
            needed(
                Some(&host),
                &private.to_string(),
                DEFAULT_PORT,
                &[peer(2, "10.42.0.4/32")]
            ),
            Change::Nothing
        );
    }

    /// A peer that differs is set on its own, and one nobody wants is
    /// removed — so a node joining does not cost the peers already there
    /// their sessions.
    #[test]
    fn only_the_peers_that_moved_are_touched() {
        let private = key(1);
        let staying = peer(2, "10.42.0.4/32");
        let arriving = peer(3, "10.42.0.5/32");
        let leaving = peer(4, "10.42.0.6/32");
        let host = kernel(
            &private,
            DEFAULT_PORT,
            vec![staying.clone(), leaving.clone()],
        );

        let change = needed(
            Some(&host),
            &private.to_string(),
            DEFAULT_PORT,
            &[staying, arriving.clone()],
        );
        match change {
            Change::Peers { set, gone } => {
                assert_eq!(set.len(), 1, "only the new peer");
                assert_eq!(set[0].public_key, arriving.public_key);
                assert_eq!(gone, vec![leaving.public_key]);
            }
            other => panic!("expected the two peers, got {other:?}"),
        }
    }

    /// A peer whose address moved is told, rather than left pointing at
    /// where the node used to be — the comparison has to be about the
    /// fields this node writes, not about the peer existing.
    #[test]
    fn a_peer_whose_allowed_address_changed_is_told() {
        let private = key(1);
        let host = kernel(&private, DEFAULT_PORT, vec![peer(2, "10.42.0.4/32")]);

        let change = needed(
            Some(&host),
            &private.to_string(),
            DEFAULT_PORT,
            &[peer(2, "10.42.0.9/32")],
        );
        assert!(
            matches!(&change, Change::Peers { set, gone } if set.len() == 1 && gone.is_empty()),
            "expected the one peer to be set, got {change:?}"
        );
    }

    /// This node's own identity on the overlay. There is nothing to
    /// preserve when the key changes — every session was derived from the
    /// old one — and a different port is an interface nobody can reach.
    #[test]
    fn a_different_key_or_port_rebuilds_the_interface() {
        let private = key(1);
        let wanted = vec![peer(2, "10.42.0.4/32")];

        let elsewhere = kernel(&key(9), DEFAULT_PORT, wanted.clone());
        assert_eq!(
            needed(
                Some(&elsewhere),
                &private.to_string(),
                DEFAULT_PORT,
                &wanted
            ),
            Change::Everything("a different key"),
            "a key that is not this node's"
        );

        let other_port = kernel(&private, 51821, wanted.clone());
        assert_eq!(
            needed(
                Some(&other_port),
                &private.to_string(),
                DEFAULT_PORT,
                &wanted
            ),
            Change::Everything("a different listen port"),
            "a port nobody is dialling"
        );

        assert_eq!(
            needed(None, &private.to_string(), DEFAULT_PORT, &wanted),
            Change::Everything("the interface could not be read"),
            "an interface that could not be read is one that is not there"
        );
    }

    /// The one the nodes found. WireGuard clamps a private key when it
    /// takes it, so what the kernel hands back is never quite the value in
    /// the database — and comparing the bytes rebuilt a perfectly healthy
    /// interface at every start, on both test nodes, which is the failure
    /// this whole comparison exists to prevent.
    #[test]
    fn a_key_the_kernel_clamped_is_the_same_key() {
        let stored = key(1);

        let mut clamped = stored.as_array();
        clamped[0] &= 248;
        clamped[31] = (clamped[31] & 127) | 64;
        assert_ne!(clamped, stored.as_array(), "the clamp has to change it");

        let host = kernel(
            &Key::new(clamped),
            DEFAULT_PORT,
            vec![peer(2, "10.42.0.4/32")],
        );
        assert_eq!(
            needed(
                Some(&host),
                &stored.to_string(),
                DEFAULT_PORT,
                &[peer(2, "10.42.0.4/32")]
            ),
            Change::Nothing
        );
    }

    /// A read that comes back without a private key is not a node whose
    /// identity changed, and treating it as one rebuilt a healthy
    /// interface at every start — which is the whole failure this file is
    /// about. A peer that has completed a handshake did it against this
    /// node's public half, so the key is proved without being read.
    #[test]
    fn a_handshake_proves_the_key_the_kernel_did_not_hand_back() {
        let private = key(1);
        let mut answered = peer(2, "10.42.0.4/32");
        answered.last_handshake = Some(std::time::UNIX_EPOCH);

        let mut host = kernel(&private, DEFAULT_PORT, vec![answered.clone()]);
        host.private_key = None;

        assert_eq!(
            needed(
                Some(&host),
                &private.to_string(),
                DEFAULT_PORT,
                &[peer(2, "10.42.0.4/32")]
            ),
            Change::Nothing
        );
    }

    /// And when no peer has ever answered, the interface is the thing to
    /// suspect — there is no session to lose by rebuilding it.
    #[test]
    fn an_interface_no_peer_has_ever_answered_is_rebuilt() {
        let private = key(1);
        let mut host = kernel(&private, DEFAULT_PORT, vec![peer(2, "10.42.0.4/32")]);
        host.private_key = None;

        assert_eq!(
            needed(
                Some(&host),
                &private.to_string(),
                DEFAULT_PORT,
                &[peer(2, "10.42.0.4/32")]
            ),
            Change::Everything("no peer has ever completed a handshake")
        );
    }

    /// A node that has joined nothing and enrolled nobody has no
    /// overlay, and must not grow an interface for a network of one.
    #[tokio::test]
    async fn a_node_on_no_overlay_brings_nothing_up() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");

        assert_eq!(ensure(&database, &config).await.expect("ensure"), None);
    }

    /// The asymmetry the whole design rests on: a node dials the peer
    /// it can reach and stays quiet towards the one it cannot, because
    /// a private node's address belongs to a NAT and guessing it would
    /// be worse than waiting to be dialled.
    #[tokio::test]
    async fn only_a_peer_with_an_address_is_dialled() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let me = super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");

        // A public authority, reachable, and a private node that is not.
        for (id, kind, endpoint, address) in [
            (
                "nd-hub",
                super::super::Kind::Public,
                Some("localhost:443"),
                "10.42.0.1",
            ),
            ("nd-private", super::super::Kind::Private, None, "10.42.0.3"),
        ] {
            super::super::save(
                &database,
                &Node {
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
                    public_key: Some(Key::generate().public_key().to_string()),
                    overlay_ip: Some(address.into()),
                    is_self: false,
                    last_seen_at: None,
                    allows: Vec::new(),
                    ca_pem: None,
                },
            )
            .await
            .expect("save");
        }

        let peers = peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers");
        assert_eq!(peers.len(), 2);

        let dialled: Vec<&Peer> = peers.iter().filter(|p| p.endpoint.is_some()).collect();
        assert_eq!(dialled.len(), 1, "both or neither were dialled");
        assert_eq!(
            dialled[0].persistent_keepalive_interval,
            Some(KEEPALIVE),
            "the node doing the dialling is the one that has to hold the NAT open"
        );
        assert!(
            peers
                .iter()
                .filter(|p| p.endpoint.is_none())
                .all(|p| p.persistent_keepalive_interval == Some(0)),
            "a keepalive towards a peer with no address is packets into nowhere — and \
             nought is said out loud, because a field left unset asks the kernel to keep \
             whatever it already has"
        );
    }

    /// The four states a person has to be able to tell apart.
    ///
    /// The two that matter most look identical in the kernel: a peer with
    /// no endpoint and no handshake is *healthy* on a public node — that
    /// peer dials in — and is the end of the road on a private one. Naming
    /// them apart is the whole reason this function takes `me`.
    #[test]
    fn what_is_happening_with_each_node_is_four_different_things() {
        let node = |id: &str, key: Option<&str>| Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: id.into(),
            name: id.into(),
            kind: super::super::Kind::Private,
            endpoint: None,
            public_key: key.map(str::to_string),
            overlay_ip: key.map(|_| "10.42.0.9".into()),
            is_self: false,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: None,
        };
        let public = Node {
            endpoint: Some("hub.example:443".into()),
            kind: super::super::Kind::Public,
            is_self: true,
            ..node("nd-me", Some("mine"))
        };
        let private = Node {
            is_self: true,
            ..node("nd-me", Some("mine"))
        };

        // Nothing configured, nothing heard: it depends who is asking.
        let quiet = Interface {
            port: 51820,
            peers: Vec::new(),
        };
        let them = vec![node("nd-them", Some("theirs"))];
        assert_eq!(
            pair(&public, &them, &quiet, &[])[0].path,
            Path::Waiting,
            "a public node holding a private peer is right to wait"
        );
        assert_eq!(
            pair(&private, &them, &quiet, &[])[0].path,
            Path::Nowhere,
            "two private nodes with nowhere to dial have no path, and it has to be said"
        );

        // A row that has not finished joining is neither.
        assert_eq!(
            pair(&private, &[node("nd-half", None)], &quiet, &[])[0].path,
            Path::NotOnTheOverlay
        );

        // A key on the interface that no row explains.
        let stranger = Interface {
            port: 51820,
            peers: vec![Handshake {
                keepalive: 0,
                allowed_ips: Vec::new(),
                public_key: "somebody".into(),
                endpoint: None,
                last_handshake: None,
                tx_bytes: 0,
                rx_bytes: 0,
            }],
        };
        assert_eq!(
            pair(&private, &[], &stranger, &[])[0].path,
            Path::Unexplained {
                public_key: "somebody".into()
            }
        );

        // And a handshake is a session, whatever else is configured.
        let talking = Interface {
            port: 51820,
            peers: vec![Handshake {
                keepalive: 0,
                allowed_ips: Vec::new(),
                public_key: "theirs".into(),
                endpoint: Some("203.0.113.9:51820".into()),
                last_handshake: Some(now_seconds() - 30),
                tx_bytes: 1,
                rx_bytes: 1,
            }],
        };
        match &pair(&private, &them, &talking, &[])[0].path {
            Path::Session { ago, at } => {
                assert!(*ago <= 31, "{ago}");
                assert_eq!(at.as_deref(), Some("203.0.113.9:51820"));
            }
            other => panic!("{other:?}"),
        }
    }

    /// The one node-0 lived in for 94 minutes on 2026-11-23: a handshake
    /// four minutes old on a tunnel that has a keepalive, read as a
    /// session because it had a handshake at all.
    ///
    /// And the two it must not catch. A pair on one LAN sends no
    /// keepalive and may be quiet for hours; a peer that dials this one
    /// from across the internet has a keepalive on *its* side, which is
    /// read off the address it came from.
    #[test]
    fn a_tunnel_with_a_keepalive_and_an_old_handshake_is_stale() {
        let me = Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: "nd-me".into(),
            name: "me".into(),
            kind: super::super::Kind::Private,
            endpoint: None,
            public_key: Some("mine".into()),
            overlay_ip: Some("10.42.0.2".into()),
            is_self: true,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: None,
        };
        let them = vec![Node {
            id: "nd-them".into(),
            name: "them".into(),
            public_key: Some("theirs".into()),
            overlay_ip: Some("10.42.0.1".into()),
            is_self: false,
            ..me.clone()
        }];
        let lan = [super::super::lan::Held {
            address: "192.168.1.202".parse().expect("an address"),
            mask: "255.255.255.0".parse().expect("a mask"),
        }];
        let seen = |keepalive: u16, endpoint: &str, ago: u64| Interface {
            port: 51820,
            peers: vec![Handshake {
                keepalive,
                allowed_ips: Vec::new(),
                public_key: "theirs".into(),
                endpoint: Some(endpoint.into()),
                last_handshake: Some(now_seconds() - ago),
                tx_bytes: 1,
                rx_bytes: 1,
            }],
        };
        let path = |interface: &Interface| pair(&me, &them, interface, &lan)[0].path.clone();

        assert!(matches!(
            path(&seen(KEEPALIVE, "209.50.48.176:51820", 240)),
            Path::Stale { .. }
        ));
        assert!(matches!(
            path(&seen(KEEPALIVE, "209.50.48.176:51820", 60)),
            Path::Session { .. }
        ));
        assert!(
            matches!(
                path(&seen(0, "45.238.144.77:1024", 240)),
                Path::Stale { .. }
            ),
            "learned from the internet: that side dials with a keepalive"
        );
        assert!(
            matches!(
                path(&seen(0, "192.168.1.55:51820", 7200)),
                Path::Session { .. }
            ),
            "a pair on one LAN may be quiet for hours"
        );
    }

    /// A private peer on this machine's own network is dialled at its LAN
    /// address, and **without a keepalive**.
    ///
    /// Neither side of a private pair has an endpoint, so on the internet
    /// there is no path and that is accepted. On a LAN they are one hop
    /// apart. The keepalive follows the NAT, not the dialling: there is no
    /// translation to hold open here, and its absence is what makes a
    /// wrong guess silent — two sites that both number from
    /// `192.168.1.0/24` will point at each other's addresses, and with no
    /// keepalive and no traffic nothing is sent at all.
    #[tokio::test]
    async fn a_private_peer_on_this_lan_is_dialled_without_a_keepalive() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let me = super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");
        super::super::save(
            &database,
            &Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-sibling".into(),
                name: "sibling".into(),
                kind: super::super::Kind::Private,
                endpoint: None,
                public_key: Some(Key::generate().public_key().to_string()),
                overlay_ip: Some("10.42.0.5".into()),
                is_self: false,
                last_seen_at: None,
                allows: Vec::new(),
                ca_pem: None,
            },
        )
        .await
        .expect("save");

        // What it said its own addresses are. Whether *this* machine is on
        // that network decides the rest, and that is `lan::candidate`'s
        // judgement — asked here through the real path.
        let mine = super::super::lan::held();
        let on_my_network: Vec<String> = mine
            .iter()
            .map(|held| {
                let octets = held.address.octets();
                // The address next door, which is on the same network
                // whatever the mask says, and is not this machine's own.
                format!(
                    "{}.{}.{}.{}",
                    octets[0],
                    octets[1],
                    octets[2],
                    octets[3].wrapping_add(1).max(1)
                )
            })
            .collect();
        super::super::lan::remember(&database, "nd-sibling", &on_my_network)
            .await
            .expect("its addresses");

        let peers = peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers");
        let sibling = peers.first().expect("one peer");

        match on_my_network.is_empty() {
            // A machine with no network of its own — a container in CI —
            // cannot reach anybody, and says so rather than guessing.
            true => assert!(sibling.endpoint.is_none()),
            false => {
                assert!(
                    sibling.endpoint.is_some(),
                    "a sibling on this machine's own network is reachable"
                );
                assert_eq!(
                    sibling.persistent_keepalive_interval,
                    Some(0),
                    "the keepalive follows the NAT, and a LAN has none — nought rather \
                     than nothing, so the kernel is told rather than left as it was"
                );
                assert_eq!(
                    sibling.endpoint.expect("an endpoint").port(),
                    config.overlay.port,
                    "dialled on the overlay's port, not the console's"
                );
            }
        }
    }

    /// A peer is never dialled at its own overlay address.
    ///
    /// Every peer's overlay address is inside `10.42.0.0/16`, and so is
    /// `wabot0` and the gateway of every project bridge — so "on a subnet
    /// this machine has" is true of all of them. Without the refusal, each
    /// peer's tunnel would be pointed at that peer's address *inside* the
    /// tunnel.
    #[tokio::test]
    async fn a_peer_is_never_dialled_at_its_own_overlay_address() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let me = super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");
        super::super::save(
            &database,
            &Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-sibling".into(),
                name: "sibling".into(),
                kind: super::super::Kind::Private,
                endpoint: None,
                public_key: Some(Key::generate().public_key().to_string()),
                overlay_ip: Some("10.42.0.5".into()),
                is_self: false,
                last_seen_at: None,
                allows: Vec::new(),
                ca_pem: None,
            },
        )
        .await
        .expect("save");
        // A node reporting its overlay address as a local one, which is
        // what a node with `wabot0` up would do if `lan::held` did not
        // drop the platform's own space.
        super::super::lan::remember(&database, "nd-sibling", &["10.42.0.5".to_string()])
            .await
            .expect("its addresses");

        let peers = peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers");
        assert!(
            peers.first().expect("one peer").endpoint.is_none(),
            "the tunnel was pointed at an address inside itself"
        );
    }

    /// AllowedIPs is authorisation, not just routing. A peer allowed the
    /// whole subnet could send a packet claiming to be any node on the
    /// overlay and the kernel would accept it.
    #[tokio::test]
    async fn a_peer_is_allowed_exactly_its_own_address() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let me = super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");
        super::super::save(
            &database,
            &Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: None,
                id: "nd-hub".into(),
                name: "hub".into(),
                kind: super::super::Kind::Public,
                endpoint: None,
                public_key: Some(Key::generate().public_key().to_string()),
                overlay_ip: Some("10.42.0.1".into()),
                is_self: false,
                last_seen_at: None,
                allows: Vec::new(),
                ca_pem: None,
            },
        )
        .await
        .expect("save");

        let peers = peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers");
        assert_eq!(peers[0].allowed_ips.len(), 1);
        assert_eq!(peers[0].allowed_ips[0].to_string(), "10.42.0.1/32");
    }

    /// A row that has not finished joining is skipped, not refused: it
    /// is a legitimate row that WireGuard cannot yet be told about, and
    /// failing the whole overlay over one of them would take the
    /// working peers down with it.
    #[tokio::test]
    async fn a_half_joined_node_is_not_a_peer() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let me = super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");

        for (id, key, address) in [
            ("nd-nokey", None, Some("10.42.0.4")),
            (
                "nd-noaddress",
                Some(Key::generate().public_key().to_string()),
                None,
            ),
        ] {
            super::super::save(
                &database,
                &Node {
                    update_note: None,
                    version: None,
                    wanted_version: None,
                    usage: None,
                    draining_at: None,
                    capacity: None,
                    id: id.into(),
                    name: id.into(),
                    kind: super::super::Kind::Private,
                    endpoint: None,
                    public_key: key,
                    overlay_ip: address.map(str::to_string),
                    is_self: false,
                    last_seen_at: None,
                    allows: Vec::new(),
                    ca_pem: None,
                },
            )
            .await
            .expect("save");
        }

        assert!(peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers")
            .is_empty());
    }

    /// Two nodes configured with different `overlay.port`s dialled each
    /// other at their own and never met; and a node that moved would be
    /// dialled at the port it left. A peer is dialled at the port it said,
    /// and at this node's configured one only when it has said nothing —
    /// never at a port this node moved to, which says where *this* node
    /// listens.
    #[tokio::test]
    async fn a_peer_is_dialled_at_the_port_it_said() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let config = Config::default();
        let me = super::super::ensure_self(&database, &config)
            .await
            .expect("seeded");
        super::super::port::move_to(&database, 60001)
            .await
            .expect("moved");

        for id in ["nd-said", "nd-silent"] {
            super::super::save(
                &database,
                &Node {
                    update_note: None,
                    version: None,
                    wanted_version: None,
                    usage: None,
                    draining_at: None,
                    capacity: None,
                    id: id.into(),
                    name: id.into(),
                    kind: super::super::Kind::Public,
                    endpoint: Some("localhost:443".into()),
                    public_key: Some(Key::generate().public_key().to_string()),
                    overlay_ip: Some(match id {
                        "nd-said" => "10.42.0.1".into(),
                        _ => "10.42.0.3".into(),
                    }),
                    is_self: false,
                    last_seen_at: None,
                    allows: Vec::new(),
                    ca_pem: None,
                },
            )
            .await
            .expect("save");
        }
        super::super::port::remember(&database, "nd-said", 53122)
            .await
            .expect("its port");

        let rows = super::super::all(&database).await.expect("rows");
        let key_of = |id: &str| {
            rows.iter()
                .find(|node| node.id == id)
                .and_then(|node| node.public_key.clone())
                .expect("a key")
        };
        let peers = peers(&database, &config, &me, &Steer::default())
            .await
            .expect("peers");
        let port_of = |id: &str| {
            peers
                .iter()
                .find(|peer| peer.public_key.to_string() == key_of(id))
                .and_then(|peer| peer.endpoint)
                .map(|endpoint| endpoint.port())
        };

        assert_eq!(port_of("nd-said"), Some(53122));
        assert_eq!(port_of("nd-silent"), Some(config.overlay.port));
    }

    /// A resolver that answers in a different order must not move a
    /// tunnel that works, and a tunnel that died is tried at the next
    /// address — the `AAAA` on a machine whose IPv6 is broken.
    #[test]
    fn a_dead_address_gives_way_to_the_next_and_a_working_one_stays() {
        let v6: SocketAddr = "[2001:db8::1]:51820".parse().expect("v6");
        let v4: SocketAddr = "203.0.113.1:51820".parse().expect("v4");
        let moved: SocketAddr = "203.0.113.2:51820".parse().expect("moved");

        assert_eq!(choose(&[v6, v4], None, false), Some(v6));
        assert_eq!(choose(&[v6, v4], Some(&v4), false), Some(v4));
        assert_eq!(choose(&[v6, v4], Some(&v6), true), Some(v4));
        assert_eq!(choose(&[v6, v4], Some(&v4), true), Some(v6));
        assert_eq!(choose(&[v4], Some(&v4), true), Some(v4));
        assert_eq!(choose(&[moved], Some(&v4), false), Some(moved));
        assert_eq!(choose(&[], Some(&v4), true), None);
    }
}
