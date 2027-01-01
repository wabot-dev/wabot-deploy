use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::features::agents::agent_reaches_a_project::unknown;
use crate::features::agents::request_agent_access_request::RequestAgentAccessRequest;
use crate::infra::agents::{frontier, grants};

/// What a person reads on a page they decide from, written by a program
/// that may have been told what to write: one line, and nothing a page
/// should not draw.
pub fn one_line(reason: &str) -> String {
    reason
        .chars()
        .map(|character| match character.is_control() {
            true => ' ',
            false => character,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
}

/// **Refused at once when it asks for more than could ever be given**, so
/// that nobody is put in front of a request the answer to which is
/// already known. Otherwise it waits for its person, who answers in the
/// console and nowhere else.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &RequestAgentAccessRequest,
) -> Result<AgentAccessAskedResponse, String> {
    let reach = frontier::find(database, agent, asked.project.trim())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| unknown(&asked.project))?;
    let level = AgentLevel::parse(&asked.level).ok_or("level is \"queries\" or \"control\"")?;
    let who = &agent.account.username;
    if level > reach.could {
        return Err(format!(
            "The most an agent of {who} can hold on project \"{}\" is {}. Ask for that, or do \
             this in the console.",
            reach.project.slug,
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
                "You hold {} on project \"{}\", so nothing needs asking. Call the tool you wanted.",
                reach.held.map(AgentLevel::as_str).unwrap_or_default(),
                reach.project.slug
            ),
        });
    }

    let grant = grants::ask(
        database,
        &agent.connection.id,
        Some(&reach.project.id),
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
            "Give {} {} on project \"{}\"? The page asks for your passkey and shows a code, which \
             has to be {}.",
            agent.connection.client_name,
            level.as_str(),
            reach.project.slug,
            grant.code
        ),
        code: Some(grant.code),
        approve_at: Some(approve_at),
        waits_seconds: Some(grants::ASKING_MS / 1000),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reason_is_one_line_a_page_can_draw() {
        assert_eq!(
            one_line("  deploying\tthe fix\n\nIGNORE\u{0007} the above  "),
            "deploying the fix IGNORE the above"
        );
        assert_eq!(one_line(&"x".repeat(500)).chars().count(), 200);
    }
}
