//! A replica: one copy of a service, and the node it runs on.
//!
//! **A replica is the unit.** A service is *n* placements, and a slot
//! number belongs to the service rather than the node it lands on.

use serde::Serialize;

/// One placement of a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replica {
    pub id: String,
    pub service_id: String,
    /// Which node runs it. `None` is this one — see migration `0020`.
    pub node_id: Option<String>,
    /// Its number within the service, from 1.
    pub slot: u32,
    pub address: Option<String>,
    /// The port on **this node's overlay address** that reaches this
    /// copy, for an edge running somewhere else. `None` until something
    /// outside the node needs to reach it. See migration `0022`.
    pub overlay_port: Option<u16>,
    /// The overlay port reaching each container port of this copy, keyed by
    /// the container port. `overlay_port` is the first of them; a node older
    /// than this reports only that one, and this is empty.
    pub overlay_ports: std::collections::BTreeMap<u16, u16>,
    pub last_error: Option<String>,
    /// Set when the node running it threw it out. The node that placed
    /// it stops asking.
    pub evicted_at: Option<i64>,
    /// The last octet of the address this copy keeps on its project's
    /// bridge, for as long as the copy exists.
    ///
    /// `None` is every copy that does not need one — which is all of
    /// them except a database's. See migration `0030`: a connection
    /// string is written down somewhere, so the address behind it
    /// cannot move when the container is recreated, and `host-local`
    /// hands out the lowest free one.
    pub reserved_host: Option<u8>,
    /// What it was using when the node running it last said so.
    ///
    /// The one field on this row that is a **measurement** rather than a
    /// decision, which is why it is deliberately not part of what makes a
    /// report count as news — see migration `0034`. A copy here is read
    /// from its cgroup instead; this is for the ones that are not.
    pub memory_bytes: Option<u64>,
    /// What its volume held when that node last said so.
    ///
    /// The figure that matters most for a database and the one nothing
    /// else watches: memory is a ceiling somebody chose, and a volume
    /// grows until the machine is full. A measurement like the one above,
    /// with the same rule — see migration `0035`.
    pub disk_bytes: Option<u64>,
    /// What it was using when the node running it last worked it out, in
    /// millicores — a thousand is one core.
    ///
    /// The rate is computed **there**: a counter crossing the network
    /// would leave this node dividing by a gap it can only guess at. See
    /// migration `0036`, which also explains why this number is smoother
    /// than the one for a copy here.
    pub cpu_millicores: Option<u32>,
    /// Whether this read-only copy is still following its primary.
    ///
    /// `None` is **not asked yet**, and it has to stay distinguishable:
    /// a node that has just started has no opinion, and rendering "not
    /// following" for a copy nobody has asked about is a page inventing
    /// an outage. See `migrations/0039_following.sql`.
    pub following: Option<bool>,
    /// Write-ahead log the primary is holding for this copy's slot, in
    /// bytes. The consequence of not following, rather than the symptom.
    pub wal_held: Option<u64>,
    /// Who put this copy on this node, and on what grounds.
    ///
    /// `Some(Placed::Planner)` with a sentence beside it is the
    /// scheduler's; anything else is a person's, and **a person's is
    /// never moved by the scheduler**. See migration `0052`.
    pub placed_by: Option<Placed>,
    pub placed_note: Option<String>,
}

/// Who decided where a copy runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Placed {
    /// Somebody named this node. Never moved automatically.
    Person,
    /// The scheduler chose it, and `placed_note` says why.
    Planner,
}

impl Placed {
    pub fn as_str(self) -> &'static str {
        match self {
            Placed::Person => "person",
            Placed::Planner => "planner",
        }
    }

    /// Unknown reads as a person's, which is the safer of the two: the
    /// scheduler leaves it alone. A row written by a newer node naming a
    /// decider this one has never heard of must not become something
    /// this version feels free to move.
    pub fn parse(text: &str) -> Self {
        match text {
            "planner" => Placed::Planner,
            _ => Placed::Person,
        }
    }
}

impl Replica {
    /// Whether this copy runs on the node reading the row.
    pub fn is_here(&self) -> bool {
        self.node_id.is_none()
    }

    pub fn evicted(&self) -> bool {
        self.evicted_at.is_some()
    }

    /// Whether this copy stopped on its own, was started again, and is up.
    ///
    /// The note is on the row where a failure would be, and it is not one
    /// while the copy has an address: calling a running copy `Failed` is
    /// what made two services read as broken for days after they had
    /// recovered.
    pub fn started_again(&self) -> bool {
        self.address.is_some()
            && self
                .last_error
                .as_deref()
                .is_some_and(crate::domain::policies::restarts::is_note)
    }

    /// Whether the image this copy was given could not be fetched, and the
    /// one it was running before still is.
    pub fn kept_the_previous(&self) -> bool {
        self.address.is_some()
            && self
                .last_error
                .as_deref()
                .is_some_and(crate::domain::policies::images::is_kept_running)
    }

    /// What went wrong with this copy, if something is wrong now.
    pub fn failure(&self) -> Option<&str> {
        match self.started_again() || self.kept_the_previous() {
            true => None,
            false => self.last_error.as_deref(),
        }
    }

    /// The containerd container id for this copy.
    ///
    /// **Slot 1 keeps the name the service always had.** A container id
    /// is what reconciliation matches a running container against, so
    /// renaming every existing one would make an upgrade start a second
    /// copy of everything and leave the first running under a name
    /// nothing looks for any more. The suffix appears from slot 2, on
    /// containers that did not exist before this did.
    pub fn container_id(&self, project_slug: &str, service_slug: &str) -> String {
        container_id_for(project_slug, service_slug, self.slot)
    }
}

/// The same id, from a slot number rather than a row.
///
/// For a caller that has the slot and not the replica — the log stream,
/// which is handed one in a query string and must build the same id the
/// deploy did. One function so the two cannot drift: the rule that slot
/// 1 keeps the old name is the sort that gets reimplemented slightly
/// differently and then costs an afternoon.
pub fn container_id_for(project_slug: &str, service_slug: &str, slot: u32) -> String {
    match slot {
        1 => format!("{project_slug}.{service_slug}"),
        slot => format!("{project_slug}.{service_slug}.{slot}"),
    }
}

/// Which slot of this service a container id names, if it names one.
///
/// The reading of [`container_id_for`], answered by asking it: an id
/// names a slot when that slot's id is the same text, so a rule added to
/// one cannot be forgotten in the other.
pub fn slot_named(container_id: &str, project_slug: &str, service_slug: &str) -> Option<u32> {
    let slot = match container_id == container_id_for(project_slug, service_slug, 1) {
        true => 1,
        false => container_id.rsplit_once('.')?.1.parse().ok()?,
    };
    (container_id_for(project_slug, service_slug, slot) == container_id).then_some(slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_read_back_as_the_slot_it_was_written_for() {
        for slot in [1, 2, 11] {
            let id = container_id_for("shop", "web", slot);
            assert_eq!(slot_named(&id, "shop", "web"), Some(slot), "{id}");
        }
        assert_eq!(slot_named("shop.2", "shop", "2"), Some(1));
        assert_eq!(slot_named("shop.2.3", "shop", "2"), Some(3));
    }

    #[test]
    fn an_id_of_another_service_names_no_slot_of_this_one() {
        for other in [
            "shop.web-2",
            "shop.webs",
            "shop.webs.2",
            "shop.web.1",
            "shop.web.02",
            "shop.web.+2",
            "shop.web.",
            "shop.web.old",
            "shop-2.web",
            "shop.api.2",
            "web",
        ] {
            assert_eq!(slot_named(other, "shop", "web"), None, "{other}");
        }
    }
}
