//! Where a node sends the traffic for one name.
//!
//! Pure: replicas in, addresses out. **The weight is the repetition** —
//! a node running two copies appears twice and gets twice the requests,
//! and nothing computes a ratio.

use crate::domain::entities::replica::Replica;
use crate::infra::network::Node;

/// Who is going to dial the addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reader {
    /// This node, which reaches a copy of its own on the bridge.
    Here,
    Elsewhere,
}

/// Where each copy of a service answers on one container port, by copy.
///
/// A copy on the reader's own bridge is reached at the container's address
/// and the port it listens on. Any other is reached at the overlay address
/// of the node running it and the port bound there, never the container's
/// own: a bridge subnet is the same on every node, so a container address
/// names a different container on each machine that reads it.
///
/// A copy with no address, or one that reported no port, is left out: a
/// name with nothing behind it answers 404, and an invented address is a
/// request that hangs.
pub fn reached(
    reader: Reader,
    placements: &[Replica],
    nodes: &[Node],
    container_port: u16,
) -> Vec<(String, String)> {
    let mut upstreams = Vec::new();
    for replica in placements.iter().filter(|replica| !replica.evicted()) {
        if reader == Reader::Here && replica.is_here() {
            if let Some(address) = replica.address.as_deref() {
                upstreams.push((replica.id.clone(), format!("{address}:{container_port}")));
            }
            continue;
        }
        let Some(port) = reaching(replica, container_port) else {
            continue;
        };
        let overlay = match &replica.node_id {
            Some(node_id) => nodes.iter().find(|node| &node.id == node_id),
            None => nodes.iter().find(|node| node.is_self),
        }
        .and_then(|node| node.overlay_ip.clone());
        if let Some(overlay) = overlay {
            upstreams.push((replica.id.clone(), format!("{overlay}:{port}")));
        }
    }
    upstreams
}

/// The same, as the addresses alone.
pub fn upstreams(
    reader: Reader,
    placements: &[Replica],
    nodes: &[Node],
    container_port: u16,
) -> Vec<String> {
    reached(reader, placements, nodes, container_port)
        .into_iter()
        .map(|(_, address)| address)
        .collect()
}

/// The overlay port that reaches one container port of a copy.
///
/// A node older than per-port reports sent one port, which reached its
/// first named port, so that one is all there is to use. One that reports
/// per port and lists none for this container port does not answer on it,
/// and the copy is left out rather than sent somebody else's traffic.
pub fn reaching(replica: &Replica, container_port: u16) -> Option<u16> {
    match replica.overlay_ports.is_empty() {
        true => replica.overlay_port,
        false => replica.overlay_ports.get(&container_port).copied(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, overlay: &str, is_self: bool) -> crate::infra::network::Node {
        crate::infra::network::Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: id.into(),
            name: id.into(),
            kind: crate::infra::network::Kind::Public,
            endpoint: Some("198.51.100.1:51820".into()),
            public_key: None,
            overlay_ip: Some(overlay.into()),
            is_self,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: None,
        }
    }
    fn replica(node_id: Option<&str>, slot: u32, port: Option<u16>) -> Replica {
        Replica {
            id: format!("rep-{slot}"),
            service_id: "svc".into(),
            node_id: node_id.map(str::to_string),
            slot,
            address: None,
            overlay_port: port,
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

    /// The load balancing, and the whole of it: a node running two
    /// copies appears twice, so a round-robin over this list sends it
    /// twice the requests of a node running one.
    #[test]
    fn a_node_with_two_replicas_appears_twice() {
        let nodes = [
            node("nd-one", "10.42.0.1", true),
            node("nd-two", "10.42.0.2", false),
        ];
        let placements = [
            replica(None, 1, Some(30000)),
            replica(None, 2, Some(30001)),
            replica(Some("nd-two"), 3, Some(30000)),
        ];

        let upstreams = upstreams(Reader::Elsewhere, &placements, &nodes, 80);
        assert_eq!(
            upstreams,
            vec![
                "10.42.0.1:30000".to_string(),
                "10.42.0.1:30001".to_string(),
                "10.42.0.2:30000".to_string(),
            ]
        );
        assert_eq!(
            upstreams
                .iter()
                .filter(|up| up.starts_with("10.42.0.1"))
                .count(),
            2,
            "the node with two copies has to be twice as likely"
        );
    }
    /// A replica with no overlay port has reported nowhere to reach it.
    /// Guessing one would put an address in the list that answers
    /// nothing — a request that hangs rather than one that fails over.
    #[test]
    fn a_replica_with_no_port_is_left_out() {
        let nodes = [node("nd-one", "10.42.0.1", true)];
        let placements = [replica(None, 1, None), replica(None, 2, Some(30001))];

        assert_eq!(
            upstreams(Reader::Elsewhere, &placements, &nodes, 80),
            vec!["10.42.0.1:30001".to_string()]
        );
    }
    /// A copy the node running it threw out is gone, and an edge still
    /// pointing at it is sending a share of the traffic nowhere.
    #[test]
    fn an_evicted_replica_stops_receiving_traffic() {
        let nodes = [node("nd-two", "10.42.0.2", false)];
        let mut evicted = replica(Some("nd-two"), 1, Some(30000));
        evicted.evicted_at = Some(1);

        assert!(upstreams(Reader::Elsewhere, &[evicted], &nodes, 80).is_empty());
    }

    /// One list, read two ways. The node a copy runs on reaches it on the
    /// bridge, and every other node at the overlay port bound for it: the
    /// owner's route used the first and an edge's instruction the second,
    /// from two functions.
    #[test]
    fn a_copy_is_reached_on_the_bridge_only_by_its_own_node() {
        let nodes = [
            node("nd-one", "10.42.0.1", true),
            node("nd-two", "10.42.0.2", false),
        ];
        let mut here = replica(None, 1, Some(30000));
        here.address = Some("10.42.7.5".into());
        let placements = [here, replica(Some("nd-two"), 2, Some(30004))];

        assert_eq!(
            upstreams(Reader::Here, &placements, &nodes, 80),
            vec!["10.42.7.5:80".to_string(), "10.42.0.2:30004".to_string()]
        );
        assert_eq!(
            upstreams(Reader::Elsewhere, &placements, &nodes, 80),
            vec!["10.42.0.1:30000".to_string(), "10.42.0.2:30004".to_string()]
        );
    }

    /// A copy here with no address is not running, whatever port it was
    /// once given.
    #[test]
    fn a_copy_here_that_is_not_running_is_left_out_of_this_nodes_own_list() {
        let nodes = [node("nd-one", "10.42.0.1", true)];
        let placements = [replica(None, 1, Some(30000))];

        assert!(upstreams(Reader::Here, &placements, &nodes, 80).is_empty());
    }
}
