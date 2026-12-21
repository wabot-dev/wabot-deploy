use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::capability::parse_one;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_node;
use crate::features::agents::set_node_grants_request::SetNodeGrantsRequest;
use crate::features::network::node_user_set_grants;
use crate::features::network::set_grants_request::SetGrantsRequest;
use crate::infra::network::capability;

/// What this node agrees to do for another. **Asked first when it takes
/// something back**: what was being done for that node here stops, and
/// that is its projects' copies and names, whoever they belong to.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SetNodeGrantsRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let node = agent_finds_a_node::run(database, agent, &asked.node, AgentLevel::Control).await?;
    if node.is_self {
        return Err(
            "That is this node. What it offers every other node is set with \
             set_node_capabilities."
                .into(),
        );
    }
    let mut agreed = Vec::new();
    for name in &asked.agreed {
        agreed.push(parse_one(name.trim()).ok_or_else(|| {
            format!("\"{name}\" is not something a node does for another: host, edge, store, manage, dns or exit.")
        })?);
    }
    let taken: Vec<&str> = capability::granted_to(database, &node.id)
        .await
        .into_iter()
        .filter(|granted| !agreed.contains(granted))
        .map(|granted| granted.name())
        .collect();
    if !taken.is_empty() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Stop doing for node \"{}\": {}? What this node was doing for it under those ends: \
             the copies it ran for it, the names it answered for it, whichever project they \
             belong to.",
            node.name,
            taken.join(", ")
        )));
    }
    let request = SetGrantsRequest {
        node: node.id.clone(),
        agreed: agreed.clone(),
    };
    node_user_set_grants::run(database, &agent.account, &request).await?;
    let names: Vec<&str> = agreed.iter().map(|granted| granted.name()).collect();
    Ok(AgentActedResponse::Done(format!(
        "For node \"{}\" this node now does: {}.",
        node.name,
        match names.is_empty() {
            true => "nothing".to_string(),
            false => names.join(", "),
        }
    )))
}
