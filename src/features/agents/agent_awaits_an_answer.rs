//! What became of a request an agent's person was sent to the page of.

use std::time::Duration;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::{Agent, GrantStatus};
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::infra::agents::grants;
use crate::infra::clock::now_ms;

const BETWEEN_LOOKS: Duration = Duration::from_millis(500);

/// Waited for here, because the client that sent its person to the page
/// is told nothing of what they did there: its second call is all it
/// has, and that call may take as long as the page does.
///
/// **Read from the row and from nothing the client said.** Its person
/// agreeing to open the page is not an approval, and the call that says
/// they agreed is the one that would like to have been approved.
///
/// `patience` is how long the call is held open. A request outlives it:
/// past it the answer says the page is still waiting, and asking again
/// goes on waiting for the same request.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: AgentAccessAskedResponse,
    patience: Duration,
) -> Result<AgentAccessAskedResponse, String> {
    let Some(request) = asked.request.clone() else {
        return Ok(asked);
    };
    let who = &agent.account.username;
    let until = std::time::Instant::now() + patience;
    loop {
        let shown = grants::find(database, &request)
            .await
            .map_err(|error| error.to_string())?
            .filter(|shown| shown.grant.connection_id == agent.connection.id)
            .ok_or("that request is not one of this connection's")?;
        let grant = shown.grant;
        let settled = |status: &'static str, say: String| AgentAccessAskedResponse {
            status,
            code: None,
            approve_at: None,
            waits_seconds: None,
            request: None,
            waiting: false,
            beside_the_page: String::new(),
            say,
        };
        match grant.status {
            GrantStatus::Approved => {
                let minutes = ((grant.expires_at - now_ms()) / 60_000).max(1);
                return Ok(settled(
                    "granted",
                    format!(
                        "{who} gave you {}, for the next {}. Call the tool you wanted.",
                        grant.level.unwrap_or(grant.asked).as_str(),
                        match minutes >= 120 {
                            true => format!("{} hours", minutes / 60),
                            false => format!("{minutes} minutes"),
                        }
                    ),
                ));
            }
            GrantStatus::Refused => {
                return Ok(settled(
                    "refused",
                    format!("{who} refused it. Nothing is held, and nothing is waiting."),
                ))
            }
            GrantStatus::Withdrawn => {
                return Ok(settled(
                    "withdrawn",
                    "The request was taken back before it was answered. Nothing is waiting."
                        .to_string(),
                ))
            }
            GrantStatus::Pending if grant.expires_at <= now_ms() => {
                return Ok(settled(
                    "lapsed",
                    format!(
                        "{who} did not answer in five minutes, and the request lapsed. Ask \
                         again when they are there."
                    ),
                ))
            }
            GrantStatus::Pending if std::time::Instant::now() >= until => {
                return Ok(AgentAccessAskedResponse {
                    say: format!(
                        "{who} was sent to {} and has not answered yet. The code there is {}. \
                         Call this again to go on waiting for the same request.",
                        asked.approve_at.clone().unwrap_or_default(),
                        grant.code
                    ),
                    ..asked
                })
            }
            GrantStatus::Pending => tokio::time::sleep(BETWEEN_LOOKS).await,
        }
    }
}
