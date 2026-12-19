use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::features::agents::set_project_agents_command::{ceiling_named, SetProjectAgents};
use crate::features::agents::set_project_agents_request::SetProjectAgentsRequest;
use crate::infra::repositories::access;

/// **The project's, so an owner's.** Whoever may deploy there may not
/// decide that agents may: that is a way in, and it is asked of whoever
/// the project belongs to.
pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    asked: &SetProjectAgentsRequest,
) -> Result<(), String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to change".into());
    }
    let Some((project, allowed)) = access::find_project(database, account, &asked.project)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("no such project".into());
    };
    if !allowed.may_administer() {
        return Err("only an owner of this project decides what agents may hold on it".into());
    }
    SetProjectAgents {
        project: &project,
        ceiling: ceiling_named(&asked.ceiling)?,
    }
    .run(database)
    .await
}
