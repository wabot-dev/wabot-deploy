use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::install_release_request::InstallReleaseRequest;
use crate::features::updates::node_user_install_release;
use crate::infra::config::Config;
use crate::infra::update::Catalogue;

/// Always asked, and asked before the catalogue is: the question is put
/// with the tag as it was typed, and a tag no release has is refused by
/// the administrator's own use case once the person said yes.
pub async fn run(
    database: &Arc<SqliteDatabase>,
    config: &Config,
    catalogue: &Arc<Catalogue>,
    agent: &Agent,
    asked: &InstallReleaseRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let tag = asked.tag.trim();
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Install release {tag} on this node? It replaces its binary and restarts itself: \
             its console and what it routes are away while it comes back, this connection \
             with them. What a release restarts of what runs here, for every project, is in \
             its notes."
        )));
    }
    let started =
        node_user_install_release::run(database, config, catalogue, &agent.account, tag).await?;
    Ok(AgentActedResponse::Done(format!(
        "The update to {} has started. The node restarts when it is ready; describe_node \
         says the version it runs once it is back.",
        started.tag
    )))
}
