use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::backups::node_user_back_up_now;
use crate::infra::config::Config;

pub async fn run(
    database: &Arc<SqliteDatabase>,
    config: &Config,
    agent: &Agent,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    node_user_back_up_now::run(database, config, &agent.account).await?;
    Ok("A backup of this node has started. describe_backups says how it went.".to_string())
}
