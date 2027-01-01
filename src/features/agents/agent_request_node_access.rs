use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::features::agents::agent_reaches_the_node::closed;
use crate::features::agents::agent_request_access::one_line;
use crate::features::agents::request_node_access_request::RequestNodeAccessRequest;
use crate::infra::agents::{frontier, grants};

/// The node itself is asked for as a project is: refused at once when it
/// is more than could ever be given, and otherwise answered by its person
/// in the console and nowhere else.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &RequestNodeAccessRequest,
) -> Result<AgentAccessAskedResponse, String> {
    let level = AgentLevel::parse(&asked.level).ok_or("level is \"queries\" or \"control\"")?;
    let who = &agent.account.username;
    let reach = frontier::node(database, agent)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| closed(agent))?;
    if level > reach.could {
        return Err(format!(
            "The most an agent of {who} can hold on the node itself is {}. Ask for that, or do \
             this in the console.",
            reach.could.as_str()
        ));
    }
    if reach.held >= Some(level) {
        return Ok(AgentAccessAskedResponse {
            status: "held",
            code: None,
            approve_at: None,
            waits_seconds: None,
            request: None,
            waiting: false,
            beside_the_page: String::new(),
            say: format!(
                "You hold {} on the node itself, so nothing needs asking. Call the tool you wanted.",
                reach.held.map(AgentLevel::as_str).unwrap_or_default()
            ),
        });
    }

    let grant = grants::ask(
        database,
        &agent.connection.id,
        None,
        level,
        &one_line(&asked.reason),
    )
    .await
    .map_err(|error| error.to_string())?;
    let approve_at = format!(
        "{}/account/agents/requests/{}",
        agent.connection.issuer, grant.id
    );
    Ok(AgentAccessAskedResponse {
        status: "waiting for approval",
        say: format!(
            "Tell {who}: open {approve_at} in the console, check that the code there is {}, and \
             approve it with their passkey. It waits five minutes. You cannot approve it, and \
             neither can this chat. Call the tool you wanted again once they have.",
            grant.code
        ),
        request: Some(grant.id),
        waiting: grant.status == crate::domain::entities::agent::GrantStatus::Pending,
        beside_the_page: format!(
            "Give {} {} on the node itself? The page asks for your passkey and shows a code, \
             which has to be {}.",
            agent.connection.client_name,
            level.as_str(),
            grant.code
        ),
        code: Some(grant.code),
        approve_at: Some(approve_at),
        waits_seconds: Some(grants::ASKING_MS / 1000),
    })
}
