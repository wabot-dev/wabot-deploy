//! What one copy's row says, and one edge's.

pub struct ReplicaCell {
    pub(crate) badge: &'static str,
    pub(crate) dot: &'static str,
    pub(crate) word: String,
    /// The line under it: an address while it is up, a reason while it
    /// is not, empty when there is nothing to add.
    pub(crate) detail: String,
}

/// One node asked to serve one name, as far as the asking has got.
pub struct EdgeCell {
    pub(crate) badge: &'static str,
    pub(crate) dot: &'static str,
    pub(crate) word: String,
}

/// How far the instruction to one node has got.
///
/// Read off the errand and not off the tick: with nothing pending the
/// answer is that the node serves the name, and a card that wrote `Asked`
/// for every ticked box said so for ever about one already serving it.
pub fn edge_cell(latest: Option<&crate::infra::network::errand::Record>) -> EdgeCell {
    match latest {
        Some(order) if order.error.is_some() => EdgeCell {
            badge: "badge badge-danger",
            dot: "dot dot-danger",
            word: "Refused".into(),
        },
        Some(order) if order.done() => EdgeCell {
            badge: "badge badge-success",
            dot: "dot dot-success",
            word: "Serving".into(),
        },
        Some(_) => EdgeCell {
            badge: "badge badge-info",
            dot: "dot dot-info dot-pulse",
            word: "Asked".into(),
        },
        // Nothing pending and nothing refused: this node answers for the
        // name. A single-node install has never had an errand in its
        // life, and this is the branch it lives in.
        None => EdgeCell {
            badge: "badge badge-success",
            dot: "dot dot-success",
            word: "Serving".into(),
        },
    }
}

/// What one replica's row says — the **only** decision. It was made in two
/// places once, and a stopped service's remote copy read "not running" in
/// one and "waiting for that node" in the other.
pub fn replica_cell(
    replica: &crate::domain::entities::replica::Replica,
    // Whether the service is meant to be running at all. Nobody waits for
    // news about a copy that is not, here or anywhere else.
    stopped: bool,
    // Whether an instruction about it is still waiting to be collected,
    // which is a different thing from silence.
    queued: bool,
    // Whether the edge has taken it out of the rotation: its container
    // is up and nothing answers on the port. A distinct state from every
    // other one here, and the one somebody is looking for when a service
    // is "up" and losing requests.
    not_answering: bool,
) -> ReplicaCell {
    if replica.evicted() {
        return ReplicaCell {
            badge: "badge badge-warning",
            dot: "",
            word: "Evicted there".into(),
            detail: String::new(),
        };
    }
    if replica.started_again() {
        return ReplicaCell {
            badge: "badge badge-warning",
            dot: "dot dot-warning",
            word: "Started again".into(),
            detail: replica.last_error.clone().unwrap_or_default(),
        };
    }
    if replica.kept_the_previous() {
        return ReplicaCell {
            badge: "badge badge-warning",
            dot: "dot dot-warning",
            word: "Running the image before".into(),
            detail: replica.last_error.clone().unwrap_or_default(),
        };
    }
    if let Some(failure) = replica.failure() {
        return ReplicaCell {
            badge: "badge badge-danger",
            dot: "dot dot-danger",
            word: "Failed".into(),
            detail: failure.to_string(),
        };
    }
    // Running, and no longer replicating. **Above the rotation check and
    // below the failures**, which is where it belongs: nothing failed —
    // the container is up and answering — and what is wrong is that its
    // data stopped moving. A copy somebody reads from that is silently
    // hours out of date is worse than one that is down, because down is
    // visible.
    //
    // Only ever `Some(false)`: `None` is "not asked yet", and rendering
    // this for a copy nobody has asked about would be the page inventing
    // an outage.
    if replica.following == Some(false) && !replica.evicted() {
        return ReplicaCell {
            badge: "badge badge-danger",
            dot: "dot dot-danger",
            word: "Not following".into(),
            detail: match replica.wal_held {
                Some(held) if held > 0 => format!(
                    "{} of write-ahead log held for it",
                    crate::infra::node::memory::human(held)
                ),
                _ => String::new(),
            },
        };
    }
    if let Some(address) = &replica.address {
        // Running and out of the rotation. Not `Failed`, which is what
        // the *node* said about starting it, and not `Running`, which
        // would be the page agreeing with a container that is lying: the
        // process is there and nothing answers on the port it was given.
        // Warning rather than danger, because the edge has already moved
        // the traffic — this is somebody to tell, not an outage.
        if not_answering {
            return ReplicaCell {
                badge: "badge badge-warning",
                dot: "dot dot-warning",
                word: "Not answering".into(),
                detail: address.clone(),
            };
        }
        return ReplicaCell {
            badge: "badge badge-success",
            dot: "dot dot-success",
            word: "Running".into(),
            detail: address.clone(),
        };
    }
    if replica.is_here() || stopped {
        return ReplicaCell {
            badge: "badge",
            dot: "",
            word: "Not running".into(),
            detail: String::new(),
        };
    }
    match queued {
        // Written and not yet collected, which is most of what makes a
        // wait feel long.
        true => ReplicaCell {
            badge: "badge badge-info",
            dot: "dot dot-info dot-pulse",
            word: "Queued for that node".into(),
            detail: String::new(),
        },
        // Told, and nothing has come back. The node reports when it
        // collects, so this is the honest word until it does.
        false => ReplicaCell {
            badge: "badge badge-info",
            dot: "dot dot-info dot-pulse",
            word: "Waiting for that node".into(),
            detail: String::new(),
        },
    }
}
