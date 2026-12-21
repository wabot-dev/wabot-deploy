use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::account::Account;
use crate::domain::values::account_event::AccountEvent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_access_approved_response::AgentAccessApprovedResponse;
use crate::features::agents::answer_agent_access_request::AnswerAgentAccessRequest;
use crate::infra::accounts::events;
use crate::infra::agents::{frontier, grants};
use crate::infra::clock::now_ms;

pub const CLOSED: &str = "that request is closed";

/// Give an agent what it asked for, on a project or on the node itself,
/// or less, until a time.
///
/// **Checked again here, against now**: what the project lets agents
/// hold and what this person may do there themselves may both have
/// changed since the agent asked.
pub struct ApproveAgentAccess<'a> {
    pub account: &'a Account,
    pub asked: &'a AnswerAgentAccessRequest,
}

impl ApproveAgentAccess<'_> {
    pub async fn run(
        &self,
        database: &SqliteDatabase,
    ) -> Result<AgentAccessApprovedResponse, String> {
        let now = now_ms();
        let waiting = grants::find(database, &self.asked.grant_id)
            .await
            .map_err(|error| error.to_string())?
            .filter(|shown| shown.account_id == self.account.id && shown.grant.is_waiting(now))
            .ok_or(CLOSED)?;

        let level = AgentLevel::parse(&self.asked.level).ok_or("choose queries or control")?;
        if level > waiting.grant.asked {
            return Err("an agent is not given more than it asked for".into());
        }
        let scope = waiting.grant.project_id.as_deref();
        match frontier::most(database, self.account, scope)
            .await
            .map_err(|error| error.to_string())?
        {
            None if scope.is_none() => return Err("this node is closed to agents".into()),
            None => return Err("that project is closed to agents".into()),
            Some(most) if level > most => {
                return Err(format!(
                    "the most an agent of yours can hold there is {}",
                    most.as_str()
                ))
            }
            Some(_) => {}
        }
        let lasting = level
            .lasting(self.asked.hours)
            .ok_or("choose how long from the list")?;

        let until = now + lasting;
        if !grants::approve(database, &waiting.grant.id, level, until)
            .await
            .map_err(|error| error.to_string())?
        {
            return Err(CLOSED.into());
        }
        events::note(
            database,
            &self.account.id,
            AccountEvent::AgentAccessApproved,
            &format!(
                "{} · {} · {}",
                waiting.client_name,
                waiting.on(),
                level.as_str()
            ),
            self.asked.address.as_deref(),
            false,
        )
        .await;
        Ok(AgentAccessApprovedResponse {
            client_name: waiting.client_name,
            project_slug: waiting.project_slug,
            level,
            until,
        })
    }
}
