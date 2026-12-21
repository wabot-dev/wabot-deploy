use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::{Agent, Grant, GrantStatus};
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reach_response::{AgentReachResponse, NodeStanding, Reachable};
use crate::features::agents::agent_reaches_a_project::standing;
use crate::infra::agents::{frontier, grants};
use crate::infra::clock::now_ms;

const HOW: &str = "Nothing is held on a project until a person grants it. Call request_access \
     with a project, a level (\"queries\" to read, \"control\" to change) and a reason; the person \
     approves it in the console, never in this chat, and it ends on its own. A project that is \
     not listed is closed to agents, whatever else you hold. When \"node\" is listed, the node \
     itself — its machine, network and organisations — is asked for with request_node_access.";

/// When what is held ends, and what became of the last request when
/// nothing is.
fn told(
    latest: Option<&Grant>,
    held: Option<AgentLevel>,
    now: i64,
) -> (Option<i64>, Option<&'static str>) {
    let ends = latest
        .filter(|grant| held.is_some() && grant.gives(now).is_some())
        .map(|grant| (grant.expires_at - now) / 1000);
    let last_request = latest.filter(|_| held.is_none()).map(|grant| {
        let live = match grant.status {
            GrantStatus::Pending => grant.is_waiting(now),
            _ => grant.gives(now).is_some(),
        };
        standing(grant.status, live)
    });
    (ends, last_request)
}

/// **A project closed to agents is not in the list**, and neither is one
/// the person cannot see: a name here is a name sent to a model's
/// provider.
pub async fn run(database: &SqliteDatabase, agent: &Agent) -> Result<AgentReachResponse, String> {
    let now = now_ms();
    let mut projects = Vec::new();
    for reach in frontier::all(database, agent)
        .await
        .map_err(|error| error.to_string())?
    {
        let latest = grants::latest(database, &agent.connection.id, Some(&reach.project.id))
            .await
            .map_err(|error| error.to_string())?;
        let (ends_in_seconds, last_request) = told(latest.as_ref(), reach.held, now);
        projects.push(Reachable {
            project: reach.project.slug,
            name: reach.project.name,
            may_hold: reach.could.as_str(),
            holds: reach.held.map(|level| level.as_str()),
            ends_in_seconds,
            last_request,
        });
    }
    let node = match frontier::node(database, agent)
        .await
        .map_err(|error| error.to_string())?
    {
        Some(reach) => {
            let latest = grants::latest(database, &agent.connection.id, None)
                .await
                .map_err(|error| error.to_string())?;
            let (ends_in_seconds, last_request) = told(latest.as_ref(), reach.held, now);
            Some(NodeStanding {
                may_hold: reach.could.as_str(),
                holds: reach.held.map(|level| level.as_str()),
                ends_in_seconds,
                last_request,
            })
        }
        None => None,
    };
    Ok(AgentReachResponse {
        agent: agent.connection.client_name.clone(),
        acting_for: agent.account.username.clone(),
        console: agent.connection.issuer.clone(),
        node,
        projects,
        how: HOW,
    })
}
