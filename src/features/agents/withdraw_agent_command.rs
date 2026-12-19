use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::account::Account;
use crate::domain::values::account_event::AccountEvent;
use crate::features::agents::withdraw_agent_request::WithdrawAgentRequest;
use crate::infra::accounts::events;
use crate::infra::agents::connections;

/// End a connection. Its tokens stop at the next call, and whatever it
/// was granted or was asking for ends with it.
pub struct WithdrawAgent<'a> {
    pub account: &'a Account,
    pub asked: &'a WithdrawAgentRequest,
}

impl WithdrawAgent<'_> {
    pub async fn run(&self, database: &SqliteDatabase) -> Result<(), String> {
        let withdrawn =
            connections::withdraw(database, &self.account.id, &self.asked.connection_id)
                .await
                .map_err(|error| error.to_string())?
                .ok_or("that agent is not connected any more")?;
        events::note(
            database,
            &self.account.id,
            AccountEvent::AgentWithdrawn,
            &withdrawn.client_name,
            self.asked.address.as_deref(),
            false,
        )
        .await;
        Ok(())
    }
}
