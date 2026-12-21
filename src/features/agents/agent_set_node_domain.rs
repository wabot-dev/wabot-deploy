use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::set_node_domain_request::SetNodeDomainRequest;
use crate::features::node::domain_settled_response::DomainSettledResponse;
use crate::features::node::node_user_set_node_domain;
use crate::infra::config::Config;
use crate::infra::deploy::Deployer;
use crate::infra::node::settings;

/// Always asked: the node's name is where its console, its registry and
/// every name under it answer, and where every passkey and every agent
/// was made — this one included.
pub async fn run(
    database: &SqliteDatabase,
    config: &Config,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetNodeDomainRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let wanted = asked.domain.trim();
    if !confirmed {
        let now = settings::domain(database).await;
        return Ok(AgentActedResponse::Ask(format!(
            "Change this node's own name from {} to {}? Its console, its registry and every \
             service name under it move with it, for every project. Passkeys and agents made \
             at the old name do not work at the new one, this connection included.",
            now.as_deref().unwrap_or("none"),
            match wanted.is_empty() {
                true => "none",
                false => wanted,
            }
        )));
    }
    let settled =
        node_user_set_node_domain::run(database, config, deployer, &agent.account, wanted).await?;
    Ok(AgentActedResponse::Done(match settled {
        DomainSettledResponse::Named { domain, addresses } => format!(
            "This node answers at {domain}, which resolves to {}. Connect again there: this \
             connection was made at the old name.",
            addresses.join(", ")
        ),
        DomainSettledResponse::Cleared => "This node has no name of its own now.".to_string(),
    }))
}
