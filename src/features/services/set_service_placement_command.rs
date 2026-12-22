use std::collections::BTreeSet;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::infra::deploy::quotas;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::replicas;

/// Where copies added by the count control go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// A machine somebody named. `None` is this one.
    Named(Option<String>),
    /// Wherever there is room, decided per copy — see
    /// `deploy::planner`.
    Anywhere,
}

/// What this command needs from the node it runs on.
///
/// Three things travel together through every step of a placement, and
/// naming them once keeps the signatures readable — and under clippy's
/// argument count, which is the same complaint in a lint.
#[derive(Clone, Copy)]
pub struct On<'a> {
    pub database: &'a SqliteDatabase,
    pub deployer: &'a Deployer,
}

/// Where a service's copies run, and how many there are.
///
/// **A replica is the unit.** A service is *n* placements, and a slot
/// number belongs to the service rather than the node it lands on.
pub struct SetServicePlacement<'a> {
    pub project: &'a Project,
    pub service: &'a Service,
    /// Where each copy named is asked to be, by slot: empty is this node.
    /// A slot not named stays where it is.
    pub slots: &'a [(u32, String)],
    pub replicas: &'a str,
    /// `ANYWHERE`, empty for here, or a node id.
    pub on: &'a str,
}

impl SetServicePlacement<'_> {
    pub async fn run(&self, on: On<'_>) -> Result<(), String> {
        if let Some(engine) = self
            .service
            .kind
            .engine()
            .filter(|engine| !engine.has_standbys())
        {
            if self.replicas.trim().parse::<u32>().unwrap_or(1) != 1 {
                return Err(format!(
                    "a {} database runs as one copy: read-only copies are not built for it yet",
                    engine.label()
                ));
            }
        }
        if self.service.kind.is_store() && self.replicas.trim().parse::<u32>().unwrap_or(1) != 1 {
            return Err("a store runs as one copy: Garage across nodes is not built for it".into());
        }
        let keeps = on.deployer.keeps_volumes(self.service).await;
        let (database, deployer) = (on.database, on.deployer);
        let placements = replicas::of_service(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?;

        // Every question before any answer. The moves used to run first,
        // so a count out of range or a quota refusal came back after a
        // copy had already been stopped here and pointed somewhere else —
        // the page said "refused" about a change that was half made.
        let moves: Vec<(&crate::domain::entities::replica::Replica, Option<String>)> = placements
            .iter()
            .filter_map(|replica| {
                let (_, chosen) = self.slots.iter().find(|(slot, _)| *slot == replica.slot)?;
                let chosen = chosen.trim();
                let wanted = (!chosen.is_empty()).then(|| chosen.to_string());
                (wanted.as_deref() != replica.node_id.as_deref()).then_some((replica, wanted))
            })
            .collect();

        // The moved copy would start empty, and what it wrote would stay
        // behind with no row naming it.
        if keeps && !moves.is_empty() {
            return Err(
                "this service keeps a volume, which stays on the node each copy runs on: \
                 nothing carries it to another"
                    .into(),
            );
        }
        if self.service.kind.is_store() && !moves.is_empty() {
            return Err(
                "a store stays on the node it was made on: its objects are a directory there, \
                 and nothing carries them to another"
                    .into(),
            );
        }
        // A database's primary stays where it was made. Moving one that
        // holds data is a switchover — a standby caught up, writes
        // stopped, the standby promoted — and none of that exists, so the
        // move used to stop the copy here and start nothing there.
        if let Some(row) =
            crate::infra::repositories::databases::of_service(on.database, &self.service.id)
                .await
                .map_err(|error| error.to_string())?
        {
            if moves
                .iter()
                .any(|(replica, _)| replica.slot == row.primary_slot)
            {
                return Err(format!(
                    "#{} is the primary, and a primary stays on the node it was made on: \
                     moving one that holds data is not something this node can do yet",
                    row.primary_slot
                ));
            }
        }

        let wanted: u32 = self.replicas.trim().parse().unwrap_or(1);
        if !(1..=16).contains(&wanted) {
            return Err("a service runs between 1 and 16 replicas".into());
        }
        let adds = wanted as usize > placements.len();

        let placement = match self.on.trim() {
            "anywhere" => Placement::Anywhere,
            "" => Placement::Named(None),
            // The selector for new copies, with none being added. Moving
            // the only copy of a service by choosing a node here did
            // nothing and said nothing: the count was already one, so no
            // copy was made, and the node was sent an instruction to run
            // none — found on node-0, three times in two minutes, by an
            // organisation trying to move its service.
            _ if moves.is_empty() && wanted as usize == placements.len() => {
                return Err(
                    "nothing was added, so there was no new copy to put on that node \
                     — to move a copy, pick its node in its own row"
                        .into(),
                );
            }
            _ if !adds => Placement::Named(None),
            node => {
                agreed(database, self.service, node).await?;
                if keeps {
                    keeps_volumes_on(database, node).await?;
                }
                Placement::Named(Some(node.to_string()))
            }
        };
        for (_, node) in &moves {
            if let Some(node) = node {
                agreed(database, self.service, node).await?;
            }
        }
        for (node, copies) in left_holding_more(&placements, &moves, wanted, &placement) {
            let row = match &node {
                Some(id) => crate::infra::network::find(database, id)
                    .await
                    .map_err(|error| error.to_string())?,
                None => None,
            };
            if let Some(reason) = deployer
                .room_on(
                    row.as_ref(),
                    self.service,
                    self.service.memory_limit,
                    copies,
                )
                .await
            {
                return Err(reason);
            }
        }

        // The organisation's ceiling before the node's, for the same
        // reason as everywhere else: it is the more general refusal.
        if let Some(reason) = quotas::admits(
            database,
            self.project,
            self.service,
            self.service.memory_limit,
            self.service.cpu_millicores,
            self.service.disk_limit,
            u64::from(wanted),
        )
        .await
        .map_err(|error| error.to_string())?
        {
            return Err(reason);
        }

        let mut touched: BTreeSet<String> = placements
            .iter()
            .filter_map(|replica| replica.node_id.clone())
            .collect();
        for (replica, wanted) in moves {
            if let Some(node) = &wanted {
                touched.insert(node.clone());
            }
            // Stopped before the row moves: the container id is derived
            // from the rows, so moving first loses the handle to what is
            // still running here.
            if replica.is_here() && wanted.is_some() {
                if let Err(error) = deployer
                    .stop_replica(self.project, self.service, replica)
                    .await
                {
                    tracing::warn!(
                        slot = replica.slot,
                        %error,
                        "stopping a copy that was sent to another node"
                    );
                }
            }
            replicas::move_to(database, &replica.id, wanted.as_deref())
                .await
                .map_err(|error| error.to_string())?;
        }

        let added = resize(
            database,
            deployer,
            self.project,
            self.service,
            wanted,
            &placement,
        )
        .await?;
        touched.extend(added);

        on.deployer
            .placed(self.project, self.service, &touched)
            .await;
        Ok(())
    }
}

/// Every node that would hold more copies once the whole submit is done,
/// with how many: the moves, then the copies dropped, then the ones added
/// to a named node. `None` is this node.
///
/// Asked per node rather than per copy. One question per move refused what
/// fitted — a copy moved to a node the same submit took another off — and
/// admitted what did not: two copies moved to one node asked once each and
/// both passed. A copy placed anywhere is not counted here: the planner
/// asks for each as it chooses.
fn left_holding_more(
    placements: &[crate::domain::entities::replica::Replica],
    moves: &[(&crate::domain::entities::replica::Replica, Option<String>)],
    wanted: u32,
    placement: &Placement,
) -> Vec<(Option<String>, u64)> {
    let count = |copies: &[(u32, bool, Option<String>)]| {
        let mut held: std::collections::BTreeMap<Option<String>, u64> = Default::default();
        for (_, evicted, node) in copies {
            if !evicted {
                *held.entry(node.clone()).or_default() += 1;
            }
        }
        held
    };
    let now: Vec<(u32, bool, Option<String>)> = placements
        .iter()
        .map(|copy| (copy.slot, copy.evicted(), copy.node_id.clone()))
        .collect();
    let before = count(&now);

    // A move clears an eviction: the copy is being put somewhere it may
    // run.
    let mut after: Vec<(u32, bool, Option<String>)> = placements
        .iter()
        .map(
            |copy| match moves.iter().find(|(moved, _)| moved.id == copy.id) {
                Some((_, to)) => (copy.slot, false, to.clone()),
                None => (copy.slot, copy.evicted(), copy.node_id.clone()),
            },
        )
        .collect();
    // Dropped in the order `resize` drops them: the evicted, then the
    // highest slots.
    after.sort_by_key(|(slot, evicted, _)| (*evicted, *slot));
    after.truncate((wanted as usize).min(after.len()));
    if let Placement::Named(node) = placement {
        for _ in after.len()..wanted as usize {
            after.push((0, false, node.clone()));
        }
    }

    count(&after)
        .into_iter()
        .filter(|(node, copies)| *copies > before.get(node).copied().unwrap_or(0))
        .collect()
}

/// A node that exists and has agreed to run this for this node.
///
/// The instruction is sent only to a node that agreed, so a copy put on
/// one that has not would wait for a word that never leaves.
async fn agreed(database: &SqliteDatabase, service: &Service, node: &str) -> Result<(), String> {
    let Some(row) = crate::infra::network::find(database, node)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("no such node".into());
    };
    let agreed =
        crate::infra::network::candidates_for(database, service.kind.placement_capability())
            .await
            .map_err(|error| error.to_string())?
            .iter()
            .any(|candidate| candidate.id == row.id);
    match agreed {
        true => Ok(()),
        false => Err(format!(
            "{} has not agreed to run this for this node",
            row.name
        )),
    }
}

/// Whether a node would start a copy with the volumes its errand carries.
async fn keeps_volumes_on(database: &SqliteDatabase, node: &str) -> Result<(), String> {
    let Some(row) = crate::infra::network::find(database, node)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("no such node".into());
    };
    match crate::infra::network::errand::keeps_volumes(row.version.as_deref()) {
        true => Ok(()),
        false => Err(format!(
            "{} would start the copy without its volume: it keeps one from {} on",
            row.name,
            crate::infra::network::errand::VOLUMES_SINCE
        )),
    }
}

/// Add slots here, or take the highest-numbered ones away.
///
/// A replica on another node is refused rather than removed:
/// nothing can tell that node to stop yet, so dropping the row
/// would leave its container running with nothing naming it — the
/// worst of both, and invisible from either end.
async fn resize(
    database: &SqliteDatabase,
    deployer: &Deployer,
    project: &Project,
    service: &Service,
    wanted: u32,
    on: &Placement,
) -> Result<BTreeSet<String>, String> {
    let service_id = &service.id;
    let placements = crate::infra::repositories::replicas::of_service(database, service_id)
        .await
        .map_err(|error| error.to_string())?;

    if placements.len() as u32 > wanted {
        // Which ones go, and the order is the point. By slot number
        // alone, lowering a service with a dead #2 and a healthy #3
        // removes the healthy one and keeps the corpse — so the
        // ones already thrown out where they ran go first, and only
        // then the highest-numbered.
        let mut going: Vec<_> = placements.iter().collect();
        going.sort_by_key(|replica| (replica.evicted(), replica.slot));
        going.reverse();
        going.truncate(placements.len() - wanted as usize);

        for replica in going {
            // A copy here is this node's to stop, and nothing else
            // would: reconciliation only ever *starts* things, so
            // dropping the row alone left a container running that
            // nothing named — the count said two and the machine
            // ran three.
            //
            // One elsewhere is stopped by the node running it, when
            // the `host` errand that follows this names the slots
            // that are left. That is why the set of nodes to tell
            // is taken *before* any of this: after it there is
            // nothing left pointing at the one that lost its last
            // copy. An evicted one is already stopped — that is
            // what evicting means.
            match replica.is_here() {
                // Stopped, its row dropped, and — for a standby —
                // the directory it held, which is what makes the
                // same slot come back as a fresh copy of the
                // primary rather than as this one's leftovers.
                true => deployer
                    .forget_replica(project, service, replica)
                    .await
                    .map_err(|error| error.to_string())?,
                false => crate::infra::repositories::replicas::remove(database, &replica.id)
                    .await
                    .map_err(|error| error.to_string())?,
            }
        }
    }

    // By count, not by range: after a removal the service may hold
    // slots 1 and 3, which is already two copies. Filling
    // `1..=wanted` would put slot 2 back and undo the removal that
    // just happened — which is exactly what it did.
    let before: std::collections::BTreeSet<String> =
        crate::infra::repositories::replicas::of_service(database, service_id)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter_map(|replica| replica.node_id)
            .collect();

    match on {
        Placement::Named(node) => {
            crate::infra::repositories::replicas::ensure_count(
                database,
                service_id,
                wanted,
                node.as_deref(),
            )
            .await
            .map_err(|error| error.to_string())?;
        }
        Placement::Anywhere => {
            // Gathered once, and the copies added inside the loop are
            // counted back in by the closure — otherwise every new
            // copy lands on whichever machine was emptiest when the
            // form was submitted, which is the opposite of spreading
            // them.
            let candidates = deployer.candidates(service).await;
            let want = crate::infra::deploy::planner::Want {
                memory: service.memory_limit,
                // A database's copies exist to be on different
                // machines; a web service's exist to be more of it.
                spread_required: service.kind.is_managed(),
            };
            let service_id_owned = service_id.clone();
            crate::infra::repositories::replicas::ensure_count_where(
                database,
                service_id,
                wanted,
                |existing| {
                    let taken: Vec<&crate::domain::entities::replica::Replica> = existing
                        .iter()
                        .filter(|replica| replica.service_id == service_id_owned)
                        .filter(|replica| !replica.evicted())
                        .collect();
                    let updated: Vec<crate::infra::deploy::planner::Candidate> = candidates
                        .iter()
                        .cloned()
                        .map(|mut candidate| {
                            candidate.of_this_service = taken
                                .iter()
                                .filter(|replica| replica.node_id == candidate.node)
                                .count()
                                as u32;
                            candidate
                        })
                        .collect();
                    match crate::infra::deploy::planner::choose(&updated, want) {
                        crate::infra::deploy::planner::Choice::Chosen { node, why } => Ok((
                            node,
                            crate::domain::entities::replica::Placed::Planner,
                            Some(why),
                        )),
                        crate::infra::deploy::planner::Choice::Nowhere(reason) => Err(reason),
                    }
                },
            )
            .await
            .map_err(|error| error.to_string())?;
        }
    }

    // Which machines are newly holding one, so the caller tells them.
    Ok(
        crate::infra::repositories::replicas::of_service(database, service_id)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter_map(|replica| replica.node_id)
            .filter(|node| !before.contains(node))
            .collect(),
    )
}

/// Tell every node serving a name where its replicas are now.
///
/// Sent whenever the placement changes, because that is when the
/// answer changes: a replica moved, added or gone is a different
/// upstream list, and an edge holding the old one would send
/// requests to a container that is not there.
/// Everyone else who answers for this name, as the node being told
/// will need them.
///
/// Skipping the recipient itself, and skipping any node this one
/// cannot describe: an entry with no overlay address, no key or no
/// authority is one the far node could not dial anyway, and a peer it
/// cannot verify is one `call::to_node` refuses by design.
///
/// **This node's own authority comes from the local CA**, not from its
/// row: `ca_pem` is what *other* nodes sent about themselves, so the
/// self row has none.
/// Tell every node serving a name where its replicas are now, and
/// bring this node's own routes up to date.
///
/// Thin over `Deployer::tell_edges`, which is also called by every
/// deployment — the console's reason for calling it is latency: an
/// operator who just ticked a box should not wait for the next
/// deployment to have it happen. Both build the same payload, so
/// `queue_if_changed` keeps the second one quiet.
pub(crate) async fn dispatch_edges(
    deployer: &Deployer,
    service: &Service,
    _placements: &[crate::domain::entities::replica::Replica],
) -> Result<(), String> {
    deployer.tell_edges(service).await;
    // And this node's own, whether or not it was chosen: the choice
    // that just changed may have been to stop answering, and a route
    // left behind is a name still being served by a node nobody asked.
    deployer.sync_routes().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::replica::Replica;

    fn copy(slot: u32, node: Option<&str>) -> Replica {
        Replica {
            id: format!("rep-{slot}"),
            service_id: "svc".into(),
            node_id: node.map(str::to_string),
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

    fn far() -> Option<String> {
        Some("nd-far".to_string())
    }

    /// One question per move refused this: the node asked for "one more"
    /// was the one the same submit took a copy off.
    #[test]
    fn two_copies_changing_places_ask_nothing_of_either_node() {
        let placements = [copy(1, None), copy(2, Some("nd-far"))];
        let moves = [(&placements[0], far()), (&placements[1], None)];

        assert!(left_holding_more(&placements, &moves, 2, &Placement::Named(None)).is_empty());
    }

    /// And admitted this: each asked for one more, and each fitted.
    #[test]
    fn two_copies_moved_to_one_node_are_asked_for_together() {
        let placements = [copy(1, None), copy(2, None)];
        let moves = [(&placements[0], far()), (&placements[1], far())];

        assert_eq!(
            left_holding_more(&placements, &moves, 2, &Placement::Named(None)),
            vec![(far(), 2)]
        );
    }

    /// Neither was asked about at all: only a copy sent to another node
    /// was.
    #[test]
    fn a_copy_brought_home_and_a_copy_added_here_are_asked_of_this_node() {
        let placements = [copy(1, Some("nd-far"))];
        let home = [(&placements[0], None)];
        assert_eq!(
            left_holding_more(&placements, &home, 1, &Placement::Named(None)),
            vec![(None, 1)]
        );

        let here = [copy(1, None)];
        assert_eq!(
            left_holding_more(&here, &[], 3, &Placement::Named(None)),
            vec![(None, 3)]
        );
        assert_eq!(
            left_holding_more(&here, &[], 3, &Placement::Named(far())),
            vec![(far(), 2)]
        );
    }

    /// The copies that go are the ones `resize` takes: the highest slots.
    /// A node that keeps what it had is asked nothing.
    #[test]
    fn dropping_copies_asks_nothing() {
        let placements = [
            copy(1, None),
            copy(2, Some("nd-far")),
            copy(3, Some("nd-far")),
        ];

        assert!(left_holding_more(&placements, &[], 1, &Placement::Named(None)).is_empty());
    }
}
