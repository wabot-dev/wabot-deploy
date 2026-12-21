use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::capability::{parse_one, Capability};
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::set_node_capabilities_request::SetNodeCapabilitiesRequest;
use crate::features::node::node_user_set_capabilities;
use crate::features::node::set_capabilities_request::SetCapabilitiesRequest;
use crate::infra::config::Config;
use crate::infra::deploy::Deployer;
use crate::infra::network::capability;

/// **Asked first when it turns something off.** What a node stops
/// offering it stops doing for every project on it, the ones an agent
/// cannot see included, so that is said in the question and decided by a
/// person. Turning something on takes nothing from anybody.
pub async fn run(
    database: &SqliteDatabase,
    config: &Config,
    deployer: &Deployer,
    container: &Container,
    agent: &Agent,
    asked: &SetNodeCapabilitiesRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let mut provides = Vec::new();
    for name in &asked.provides {
        provides.push(parse_one(name.trim()).ok_or_else(|| {
            format!("\"{name}\" is not something a node offers: host, edge, store, manage, dns or exit.")
        })?);
    }
    // What needs a domain is left as it is on a node that has none, as
    // the form leaves it: so it is not something this would turn off, and
    // a question that said so would be asking about nothing.
    let addressed = crate::infra::node::settings::domain(database)
        .await
        .is_some();
    let mut off: Vec<&str> = Vec::new();
    for offered in Capability::ALL {
        if offered.needs_endpoint() && !addressed {
            continue;
        }
        if capability::provides(database, offered).await && !provides.contains(&offered) {
            off.push(offered.name());
        }
    }
    if capability::owns(database).await && !asked.owns {
        off.push("making projects and services");
    }
    if !off.is_empty() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Turn off on this node: {}? What a node stops offering it stops doing for \
             everything that runs on it, projects closed to agents included: without host it \
             runs no copy for another node, without edge it answers for no name of theirs.",
            off.join(", ")
        )));
    }
    let request = SetCapabilitiesRequest {
        provides: provides.clone(),
        owns: asked.owns,
    };
    node_user_set_capabilities::run(
        database,
        config,
        deployer,
        container,
        &agent.account,
        &request,
    )
    .await?;
    let names: Vec<&str> = provides.iter().map(|offered| offered.name()).collect();
    Ok(AgentActedResponse::Done(format!(
        "This node offers: {}. describe_node reads it back: what needs a domain stays off \
         while the node has none.",
        match names.is_empty() {
            true => "nothing".to_string(),
            false => names.join(", "),
        }
    )))
}
