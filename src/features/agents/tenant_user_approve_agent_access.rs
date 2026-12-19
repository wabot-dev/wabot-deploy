use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::features::agents::agent_access_approved_response::AgentAccessApprovedResponse;
use crate::features::agents::answer_agent_access_request::AnswerAgentAccessRequest;
use crate::features::agents::approve_agent_access_command::ApproveAgentAccess;

pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    asked: &AnswerAgentAccessRequest,
) -> Result<AgentAccessApprovedResponse, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that account is not this console's".into());
    }
    ApproveAgentAccess { account, asked }.run(database).await
}
