use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::switch_request::SwitchRequest;
use crate::features::node::node_user_set_acme;

/// **Turning it on is asked first.** From then on the node orders a
/// certificate for every name it serves, from an authority that locks an
/// account out after five failures in an hour, and the lock is the whole
/// node's.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SwitchRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    if asked.on && !confirmed {
        return Ok(AgentActedResponse::Ask(
            "Have this node order its certificates from a public authority? Accepting starts \
             orders for every name it serves; names that do not point here fail, and enough \
             failures lock the node's account with the authority for all of them."
                .to_string(),
        ));
    }
    node_user_set_acme::run(database, &agent.account, asked.on).await?;
    Ok(AgentActedResponse::Done(match asked.on {
        true => "This node orders certificates from a public authority.".to_string(),
        false => "This node orders no certificate. The ones it has are kept until they run out."
            .to_string(),
    }))
}
