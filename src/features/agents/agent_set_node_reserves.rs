use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::set_node_reserves_request::SetNodeReservesRequest;
use crate::features::node::node_user_set_reserves;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetNodeReservesRequest,
) -> Result<String, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let memory = asked.memory.as_deref().unwrap_or_default().trim();
    let cpu = asked.cpu.as_deref().unwrap_or_default().trim();
    node_user_set_reserves::run(database, deployer, &agent.account, memory, cpu).await?;
    let or_none = |typed: &str| match typed.is_empty() {
        true => "none".to_string(),
        false => typed.to_string(),
    };
    Ok(format!(
        "This node keeps back from its services: memory {}, CPU {}.",
        or_none(memory),
        or_none(cpu)
    ))
}
