//! Every other thing an agent does starts here: the project it named, if
//! it may name it, and whether it holds enough there for what it is
//! about to do.
//!
//! What comes back when it does not is **a sentence a model can act on**:
//! which project, what is missing and what to call to ask for it. An
//! agent told only "forbidden" asks its person what went wrong, and its
//! person does not know either.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::{Agent, GrantStatus};
use crate::domain::values::agents_level::AgentLevel;
use crate::infra::agents::frontier::{self, Reach};
use crate::infra::agents::grants;
use crate::infra::clock::now_ms;

pub fn unknown(slug: &str) -> String {
    format!(
        "No project \"{slug}\" is open to you. whoami lists the ones that are. A project that is \
         closed to agents is opened by one of its owners, in the console, under the project's \
         Settings › Agents."
    )
}

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    slug: &str,
    needed: AgentLevel,
) -> Result<Reach, String> {
    let reach = frontier::find(database, agent, slug.trim())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| unknown(slug))?;
    if reach.held >= Some(needed) {
        return Ok(reach);
    }

    let who = &agent.account.username;
    let project = &reach.project.slug;
    if needed > reach.could {
        return Err(format!(
            "This needs {} on project \"{project}\", and the most an agent of {who} can hold there \
             is {}. It is done in the console instead.",
            needed.as_str(),
            reach.could.as_str()
        ));
    }
    let waiting = grants::latest(database, &agent.connection.id, Some(&reach.project.id))
        .await
        .map_err(|error| error.to_string())?
        .filter(|grant| grant.is_waiting(now_ms()));
    Err(match (reach.held, waiting) {
        (_, Some(grant)) => format!(
            "Your request {} for {} on project \"{project}\" is waiting for {who} to approve it \
             in the console. Call again once they have.",
            grant.code,
            grant.asked.as_str()
        ),
        (Some(held), None) => format!(
            "You hold {} on project \"{project}\" and this needs {}. Call request_access with \
             the project, the level \"{}\" and a reason; {who} approves it in the console.",
            held.as_str(),
            needed.as_str(),
            needed.as_str()
        ),
        (None, None) => format!(
            "You hold no access on project \"{project}\". Call request_access with the project, \
             the level \"{}\" and a reason; {who} approves it in the console.",
            needed.as_str()
        ),
    })
}

/// What became of the last thing this agent asked for on a project, in a
/// word a model reads.
pub fn standing(status: GrantStatus, live: bool) -> &'static str {
    match (status, live) {
        (GrantStatus::Pending, true) => "waiting for approval",
        (GrantStatus::Pending, false) => "the request lapsed unanswered",
        (GrantStatus::Approved, true) => "held",
        (GrantStatus::Approved, false) => "ended",
        (GrantStatus::Refused, _) => "refused",
        (GrantStatus::Withdrawn, _) => "withdrawn",
    }
}
