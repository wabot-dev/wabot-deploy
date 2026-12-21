use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::switch_request::SwitchRequest;
use crate::features::node::node_user_set_buckets;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SwitchRequest,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    node_user_set_buckets::run(database, &agent.account, asked.on).await?;
    Ok(match asked.on {
        true => "This node runs stores of buckets.".to_string(),
        false => {
            "This node starts no new store of buckets. The ones running keep running.".to_string()
        }
    })
}
