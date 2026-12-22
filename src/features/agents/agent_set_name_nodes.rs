use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::capability::Capability;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::set_name_nodes_request::SetNameNodesRequest;
use crate::features::agents::{agent_finds_a_candidate, agent_finds_a_service};
use crate::features::services::set_service_edges_command::SetServiceEdges;
use crate::features::services::set_service_placement_command::dispatch_edges;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{edges, ports, replicas};

/// Which public nodes answer for one of a service's names. **Taking one
/// off asks first**: the name stops answering there, and whoever DNS
/// still sends to that node gets nothing.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetNameNodesRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let hostname = asked.hostname.trim();
    let its_own = ports::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .any(|port| port.hostname.as_deref() == Some(hostname));
    if !its_own {
        return Err(format!(
            "\"{}\" has no name \"{hostname}\". describe_service lists the ones it has.",
            service.slug
        ));
    }
    let mut chosen: Vec<String> = Vec::with_capacity(asked.nodes.len());
    let mut names: Vec<String> = Vec::with_capacity(asked.nodes.len());
    for named in &asked.nodes {
        let node = agent_finds_a_candidate::run(database, Capability::Edge, named).await?;
        if !chosen.contains(&node.id) {
            chosen.push(node.id);
            names.push(node.name);
        }
    }
    let answering = edges::nodes_for(database, hostname)
        .await
        .map_err(|error| error.to_string())?;
    let mut leaving = Vec::new();
    for id in answering.iter().filter(|id| !chosen.contains(id)) {
        leaving.push(
            crate::infra::network::find(database, id)
                .await
                .map_err(|error| error.to_string())?
                .map_or_else(|| id.clone(), |node| node.name),
        );
    }
    if !leaving.is_empty() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Stop {} answering for {hostname}, of \"{}\" in project \"{}\"? Accepting applies \
             at once: whoever DNS still sends there for that name gets no answer.",
            leaving.join(" and "),
            service.slug,
            project.slug
        )));
    }
    let dropped = SetServiceEdges {
        service: &service,
        hostname,
        chosen: &chosen,
    }
    .run(database)
    .await?;
    let placements = replicas::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?;
    dispatch_edges(deployer, &service, &placements).await?;
    for node_id in dropped {
        crate::infra::network::errand::withdraw_name(database, &node_id, hostname)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(AgentActedResponse::Done(format!(
        "{hostname} is answered by {} now.",
        match names.is_empty() {
            true => "whichever node it resolves to".to_string(),
            false => names.join(", "),
        }
    )))
}
