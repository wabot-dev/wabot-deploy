use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::account::Account;
use crate::domain::values::account_event::AccountEvent;
use crate::features::agents::answer_agent_access_request::AnswerAgentAccessRequest;
use crate::features::agents::approve_agent_access_command::CLOSED;
use crate::infra::accounts::events;
use crate::infra::agents::grants;
use crate::infra::clock::now_ms;

pub struct RefuseAgentAccess<'a> {
    pub account: &'a Account,
    pub asked: &'a AnswerAgentAccessRequest,
}

impl RefuseAgentAccess<'_> {
    pub async fn run(&self, database: &SqliteDatabase) -> Result<(), String> {
        let waiting = grants::find(database, &self.asked.grant_id)
            .await
            .map_err(|error| error.to_string())?
            .filter(|shown| shown.account_id == self.account.id && shown.grant.is_waiting(now_ms()))
            .ok_or(CLOSED)?;
        if !grants::refuse(database, &waiting.grant.id)
            .await
            .map_err(|error| error.to_string())?
        {
            return Err(CLOSED.into());
        }
        events::note(
            database,
            &self.account.id,
            AccountEvent::AgentAccessRefused,
            &format!("{} · {}", waiting.client_name, waiting.project_name),
            self.asked.address.as_deref(),
            false,
        )
        .await;
        Ok(())
    }
}
