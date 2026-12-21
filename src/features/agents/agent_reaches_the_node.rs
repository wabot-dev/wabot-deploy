//! What an agent does to the node itself starts here: whether it holds
//! enough on it, and a sentence a model can act on when it does not.
//!
//! The node is no secret to somebody connected to it, so unlike a project
//! it is never answered as though it were not there: an agent is told
//! whose it is and who opens it.

use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::infra::agents::frontier::{self, NodeReach};
use crate::infra::agents::grants;
use crate::infra::clock::now_ms;

/// Why nothing of the node can be held by this agent, whatever it asks.
pub fn closed(agent: &Agent) -> String {
    match node_user::manages_the_machine(&agent.account) {
        false => format!(
            "The node itself is its administrators', and {} is not one: nothing of it is yours \
             to ask for. whoami lists the projects you may ask about.",
            agent.account.username
        ),
        true => "This node lets no agent hold anything on the node itself. One of its \
             administrators opens it in the console, under the node's Capabilities › Agents."
            .to_string(),
    }
}

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    needed: AgentLevel,
) -> Result<NodeReach, String> {
    let who = &agent.account.username;
    let Some(reach) = frontier::node(database, agent)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err(closed(agent));
    };
    if reach.held >= Some(needed) {
        return Ok(reach);
    }
    if needed > reach.could {
        return Err(format!(
            "This needs {} of the node, and the most an agent of {who} can hold on it is {}. It \
             is done in the console instead.",
            needed.as_str(),
            reach.could.as_str()
        ));
    }
    let waiting = grants::latest(database, &agent.connection.id, None)
        .await
        .map_err(|error| error.to_string())?
        .filter(|grant| grant.is_waiting(now_ms()));
    Err(match (reach.held, waiting) {
        (_, Some(grant)) => format!(
            "Your request {} for {} of the node is waiting for {who} to approve it in the \
             console. Call again once they have.",
            grant.code,
            grant.asked.as_str()
        ),
        (Some(held), None) => format!(
            "You hold {} on the node itself and this needs {}. Call request_node_access with \
             the level \"{}\" and a reason; {who} approves it in the console.",
            held.as_str(),
            needed.as_str(),
            needed.as_str()
        ),
        (None, None) => format!(
            "You hold nothing on the node itself. Call request_node_access with the level \
             \"{}\" and a reason; {who} approves it in the console.",
            needed.as_str()
        ),
    })
}
