use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::account::Account;
use crate::domain::values::account_event::AccountEvent;
use crate::features::agents::answer_agent_access_request::AnswerAgentAccessRequest;
use crate::infra::accounts::events;
use crate::infra::agents::{frontier, grants};
use crate::infra::clock::now_ms;

/// Take back what an agent holds, before it ends on its own. **Whoever's
/// agent it is may, and so may whoever it is held on belongs to**: an
/// owner does not wait for somebody else's hours to run out on their
/// project, nor an administrator on their node. The agent's person reads it in their Activity
/// either way.
pub struct WithdrawAgentAccess<'a> {
    pub account: &'a Account,
    pub asked: &'a AnswerAgentAccessRequest,
}

impl WithdrawAgentAccess<'_> {
    pub async fn run(&self, database: &SqliteDatabase) -> Result<(), String> {
        const GONE: &str = "that access has already ended";
        let held = grants::find(database, &self.asked.grant_id)
            .await
            .map_err(|error| error.to_string())?
            .filter(|shown| shown.grant.gives(now_ms()).is_some())
            .ok_or(GONE)?;
        let theirs = held.account_id == self.account.id;
        if !theirs
            && !frontier::decides(database, self.account, held.grant.project_id.as_deref())
                .await
                .map_err(|error| error.to_string())?
        {
            return Err(GONE.into());
        }
        if !grants::withdraw(database, &held.grant.id)
            .await
            .map_err(|error| error.to_string())?
        {
            return Err(GONE.into());
        }
        events::note(
            database,
            &held.account_id,
            AccountEvent::AgentAccessWithdrawn,
            &format!("{} · {}", held.client_name, held.on()),
            self.asked.address.as_deref(),
            !theirs,
        )
        .await;
        Ok(())
    }
}
