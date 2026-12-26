use std::collections::BTreeSet;

use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::entities::service::DesiredState;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_owns_a_project;
use crate::features::agents::set_project_exits_request::SetProjectExitsRequest;
use crate::features::projects::set_exits_request::SetExitsRequest;
use crate::features::projects::{node_user_set_exits, tenant_user_set_exits};
use crate::infra::deploy::Deployer;
use crate::infra::network::errand::EGRESS_SINCE;
use crate::infra::repositories::{egress, replicas, services};

fn listed(names: &[String]) -> String {
    match names {
        [] => "the node each copy runs on".to_string(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// The nodes a project leaves for the internet through: the "Leaves
/// through" card of its Internet settings, asked for by Jorge on
/// 2026-12-25. An owner's, as that card is.
///
/// **Asked first whenever it changes them**, with every running service
/// of the project and the nodes it leaves through today: the address its
/// connections arrive from changes at once, for all of them, and
/// whatever let that address in somewhere else stops letting it in.
/// What the console would refuse is refused before the question.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetProjectExitsRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, allowed) = agent_owns_a_project::run(database, agent, &asked.project).await?;
    if !project.is_ours() {
        return Err(format!(
            "Project \"{}\" is administered from another node, and where it leaves from is \
             chosen there.",
            project.slug
        ));
    }
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let candidates = deployer
        .exit_candidates()
        .await
        .map_err(|error| error.to_string())?;
    let mut chosen = Vec::new();
    for named in asked.exits.iter().map(|named| named.trim()) {
        let Some(candidate) = candidates
            .iter()
            .find(|candidate| candidate.node_id == named || candidate.name == named)
        else {
            return Err(format!(
                "\"{named}\" has not agreed to carry this node's projects to the internet. {}",
                match candidates.is_empty() {
                    true => "No node has.".to_string(),
                    false => format!(
                        "The ones that have: {}.",
                        candidates
                            .iter()
                            .map(|candidate| candidate.name.clone())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }
            ));
        };
        if !chosen
            .iter()
            .any(|kept: &&crate::infra::deploy::egress::ExitCandidate| {
                kept.node_id == candidate.node_id
            })
        {
            chosen.push(candidate);
        }
    }
    if !chosen.is_empty() {
        let too_old = deployer
            .too_old_for_egress(&project)
            .await
            .map_err(|error| error.to_string())?;
        if !too_old.is_empty() {
            return Err(format!(
                "{} runs copies of this project on a release older than {EGRESS_SINCE}, which \
                 would send them out through itself. It has to be updated first.",
                too_old.join(", ")
            ));
        }
    }

    let nodes = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let here = nodes
        .iter()
        .find(|node| node.is_self)
        .map_or_else(|| "this node".to_string(), |node| node.name.clone());
    let held = egress::exits_of(database, &project.id)
        .await
        .map_err(said)?;
    let through_now: Vec<String> = held
        .iter()
        .map(|address| {
            nodes
                .iter()
                .find(|node| node.overlay_ip.as_deref() == Some(address.to_string().as_str()))
                .map_or_else(|| address.to_string(), |node| node.name.clone())
        })
        .collect();
    let wanted: Vec<String> = chosen
        .iter()
        .map(|candidate| candidate.name.clone())
        .collect();
    let same = held.iter().copied().collect::<BTreeSet<_>>()
        == chosen
            .iter()
            .map(|candidate| candidate.address)
            .collect::<BTreeSet<_>>();
    if same {
        return Ok(AgentActedResponse::Done(format!(
            "Project \"{}\" leaves through {} already. Nothing was changed.",
            project.slug,
            listed(&wanted)
        )));
    }

    if !confirmed {
        let mut affected = Vec::new();
        for service in services::all(database, Some(&project.id))
            .await
            .map_err(said)?
        {
            if service.desired_state != DesiredState::Running {
                continue;
            }
            let from = match through_now.is_empty() {
                false => through_now.clone(),
                true => replicas::of_service(database, &service.id)
                    .await
                    .map_err(said)?
                    .into_iter()
                    .filter(|copy| !copy.evicted())
                    .map(|copy| match &copy.node_id {
                        None => here.clone(),
                        Some(id) => nodes
                            .iter()
                            .find(|node| node.id == *id)
                            .map_or_else(|| id.clone(), |node| node.name.clone()),
                    })
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect(),
            };
            affected.push(format!(
                "{}, which leaves through {} today",
                service.slug,
                listed(&from)
            ));
        }
        return Ok(AgentActedResponse::Ask(format!(
            "Have project \"{}\" leave for the internet through {} instead of {}? It applies \
             at once, with no deployment, and changes the address every connection of its \
             services arrives from: whatever let the old one in somewhere stops letting them \
             in. {} A copy that leaves through another node sends only TCP, and nothing at all \
             while no exit answers.",
            project.slug,
            listed(&wanted),
            listed(&through_now),
            match affected.is_empty() {
                true => "None of its services is running now.".to_string(),
                false => format!("Running now: {}.", affected.join("; ")),
            }
        )));
    }

    let request = SetExitsRequest {
        exits: chosen
            .iter()
            .map(|candidate| candidate.node_id.clone())
            .collect(),
    };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_set_exits::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
        false => {
            tenant_user_set_exits::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(format!(
        "Project \"{}\" leaves for the internet through {} now.",
        project.slug,
        listed(&wanted)
    )))
}
