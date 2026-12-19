use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::features::agents::withdraw_agent_command::WithdrawAgent;
use crate::features::agents::withdraw_agent_request::WithdrawAgentRequest;

pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    asked: &WithdrawAgentRequest,
) -> Result<(), String> {
    if !tenant_user::belongs_here(account) {
        return Err("that account is not this console's".into());
    }
    WithdrawAgent { account, asked }.run(database).await
}
