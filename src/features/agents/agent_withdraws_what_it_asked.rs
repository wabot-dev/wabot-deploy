//! A request its person would not open the page of.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::infra::agents::grants;

/// Taken back rather than left to lapse: a person who said no to
/// opening the page should not find the request on their next one.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &AgentAccessAskedResponse,
) -> Result<AgentAccessAskedResponse, String> {
    if let Some(request) = &asked.request {
        let mine = grants::find(database, request)
            .await
            .map_err(|error| error.to_string())?
            .is_some_and(|shown| shown.grant.connection_id == agent.connection.id);
        if mine {
            grants::take_back(database, request)
                .await
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(AgentAccessAskedResponse {
        status: "not asked",
        code: None,
        approve_at: None,
        waits_seconds: None,
        request: None,
        waiting: false,
        beside_the_page: String::new(),
        say: format!(
            "{} did not open the page, so the request was taken back. Nothing is held, and \
             nothing is waiting.",
            agent.account.username
        ),
    })
}
