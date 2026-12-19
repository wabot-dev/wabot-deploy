use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::features::agents::answer_agent_access_request::AnswerAgentAccessRequest;
use crate::features::agents::withdraw_agent_access_command::WithdrawAgentAccess;

pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    asked: &AnswerAgentAccessRequest,
) -> Result<(), String> {
    if !tenant_user::belongs_here(account) {
        return Err("that account is not this console's".into());
    }
    WithdrawAgentAccess { account, asked }.run(database).await
}
