//! Where each port a service publishes on this node is answered.
//!
//! Pure: rows in, one target per published port out. The portmap plugin
//! and the forwards this process holds both read it, so a port cannot have
//! two owners or none because two functions each decided half.

use std::net::SocketAddr;

use crate::domain::entities::port::Port;
use crate::domain::entities::replica::Replica;
use crate::domain::entities::service::Kind;
use crate::infra::network::Node;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The kernel rewrites it to the copies here in these slots. It keeps
    /// the client's address, which a forward does not.
    Here(Vec<u32>),
    /// This process carries it to a copy on another node.
    Elsewhere(SocketAddr),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Published {
    pub host_port: u16,
    pub container_port: u16,
    pub target: Target,
}

pub struct Asked<'a> {
    pub kind: Kind,
    pub ours: bool,
    pub ports: &'a [Port],
    pub copies: &'a [Replica],
    /// A database's, whose published port is its primary's alone.
    pub primary_slot: Option<u32>,
    pub nodes: &'a [Node],
}

pub fn targets(asked: &Asked<'_>) -> Vec<Published> {
    let copies: Vec<&Replica> = asked.copies.iter().filter(|copy| !copy.evicted()).collect();
    let here: Vec<u32> = copies
        .iter()
        .filter(|copy| copy.is_here())
        .map(|copy| copy.slot)
        .collect();
    let overlay_of = |copy: &Replica| {
        asked
            .nodes
            .iter()
            .find(|node| Some(&node.id) == copy.node_id.as_ref())?
            .overlay_ip
            .clone()
    };

    let mut published = Vec::new();
    let mut carried_a_database = false;
    for port in asked.ports {
        let Some(host_port) = port.host_port else {
            continue;
        };
        let target = match (asked.primary_slot, asked.kind) {
            (Some(primary_slot), _) => {
                match copies.iter().find(|copy| copy.slot == primary_slot) {
                    Some(primary) if primary.is_here() => Some(Target::Here(vec![primary_slot])),
                    // A standby dials the primary on its first port, and
                    // that is the one the node holding it reports.
                    Some(primary) if asked.ours && !carried_a_database => {
                        carried_a_database = true;
                        primary
                            .overlay_port
                            .zip(overlay_of(primary))
                            .and_then(|(port, overlay)| format!("{overlay}:{port}").parse().ok())
                            .map(Target::Elsewhere)
                    }
                    _ => None,
                }
            }
            (None, _) if !here.is_empty() => Some(Target::Here(here.clone())),
            // Only a port reported for this container port: the one port
            // of an older node reaches its first named port, and SSH sent
            // there would meet an HTTP server. One target, so the lowest
            // slot takes it.
            (None, Kind::Container) if asked.ours => {
                let mut far = copies.clone();
                far.sort_by_key(|copy| copy.slot);
                far.iter()
                    .find_map(|copy| {
                        let reached = copy.overlay_ports.get(&port.container_port)?;
                        format!("{}:{reached}", overlay_of(copy)?).parse().ok()
                    })
                    .map(Target::Elsewhere)
            }
            (None, _) => None,
        };
        if let Some(target) = target {
            published.push(Published {
                host_port,
                container_port: port.container_port,
                target,
            });
        }
    }
    published
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, overlay: &str) -> Node {
        Node {
            update_note: None,
            version: None,
            wanted_version: None,
            usage: None,
            draining_at: None,
            capacity: None,
            id: id.into(),
            name: id.into(),
            kind: crate::infra::network::Kind::Private,
            endpoint: None,
            public_key: None,
            overlay_ip: Some(overlay.into()),
            is_self: false,
            last_seen_at: None,
            allows: Vec::new(),
            ca_pem: None,
        }
    }

    fn copy(slot: u32, on: Option<&str>) -> Replica {
        Replica {
            id: format!("rep-{slot}"),
            service_id: "svc".into(),
            node_id: on.map(str::to_string),
            slot,
            address: None,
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

    fn port(container_port: u16, host_port: Option<u16>) -> Port {
        Port {
            id: format!("port-{container_port}"),
            service_id: "svc".into(),
            container_port,
            host_port,
            hostname: None,
        }
    }

    fn asked<'a>(
        kind: Kind,
        ports: &'a [Port],
        copies: &'a [Replica],
        primary_slot: Option<u32>,
        nodes: &'a [Node],
    ) -> Asked<'a> {
        Asked {
            kind,
            ours: true,
            ports,
            copies,
            primary_slot,
            nodes,
        }
    }

    /// A copy here answers its published port through the kernel, and
    /// nothing is carried anywhere for it: a forward as well would be a
    /// second listener on the same port.
    #[test]
    fn a_port_with_a_copy_here_is_the_kernels_alone() {
        let nodes = [node("nd-far", "10.42.0.9")];
        let ports = [port(2222, Some(31000)), port(3000, None)];
        let mut far = copy(2, Some("nd-far"));
        far.overlay_ports.insert(2222, 30002);
        let copies = [copy(1, None), far];

        assert_eq!(
            targets(&asked(Kind::Container, &ports, &copies, None, &nodes)),
            vec![Published {
                host_port: 31000,
                container_port: 2222,
                target: Target::Here(vec![1]),
            }]
        );
    }

    #[test]
    fn with_no_copy_here_it_is_carried_to_the_lowest_slot_that_reported_that_port() {
        let nodes = [node("nd-far", "10.42.0.9"), node("nd-third", "10.42.0.7")];
        let ports = [port(2222, Some(31000))];
        let mut older = copy(1, Some("nd-third"));
        older.overlay_port = Some(30001);
        let mut second = copy(2, Some("nd-far"));
        second.overlay_ports.insert(2222, 30002);
        let mut third = copy(3, Some("nd-third"));
        third.overlay_ports.insert(2222, 30003);
        let copies = [third, second, older];

        assert_eq!(
            targets(&asked(Kind::Container, &ports, &copies, None, &nodes)),
            vec![Published {
                host_port: 31000,
                container_port: 2222,
                target: Target::Elsewhere("10.42.0.9:30002".parse().expect("address")),
            }]
        );
    }

    #[test]
    fn a_database_is_published_on_its_primary_wherever_that_runs() {
        let nodes = [node("nd-far", "10.42.0.9")];
        let ports = [port(5432, Some(31000))];

        let at_home = [copy(1, None), copy(2, None)];
        assert_eq!(
            targets(&asked(Kind::Postgres, &ports, &at_home, Some(1), &nodes))[0].target,
            Target::Here(vec![1]),
            "never on the standby beside it"
        );

        let mut primary = copy(1, Some("nd-far"));
        let away = [primary.clone(), copy(2, None)];
        assert!(
            targets(&asked(Kind::Postgres, &ports, &away, Some(1), &nodes)).is_empty(),
            "nothing to carry it to before that node says where it answers, and the standby \
             here does not take it meanwhile"
        );

        primary.overlay_port = Some(30005);
        let away = [primary, copy(2, None)];
        assert_eq!(
            targets(&asked(Kind::Postgres, &ports, &away, Some(1), &nodes))[0].target,
            Target::Elsewhere("10.42.0.9:30005".parse().expect("address"))
        );
    }

    #[test]
    fn a_copy_this_node_holds_for_another_is_carried_nowhere() {
        let nodes = [node("nd-far", "10.42.0.9")];
        let ports = [port(2222, Some(31000))];
        let mut far = copy(1, Some("nd-far"));
        far.overlay_ports.insert(2222, 30002);
        let copies = [far];
        let held = Asked {
            ours: false,
            ..asked(Kind::Container, &ports, &copies, None, &nodes)
        };

        assert!(targets(&held).is_empty());
    }

    #[test]
    fn a_copy_that_was_thrown_out_answers_nothing() {
        let nodes = [node("nd-far", "10.42.0.9")];
        let ports = [port(2222, Some(31000))];
        let mut evicted = copy(1, None);
        evicted.evicted_at = Some(1);
        let mut far = copy(2, Some("nd-far"));
        far.overlay_ports.insert(2222, 30002);
        let copies = [evicted, far];

        assert_eq!(
            targets(&asked(Kind::Container, &ports, &copies, None, &nodes))[0].target,
            Target::Elsewhere("10.42.0.9:30002".parse().expect("address"))
        );
    }
}
