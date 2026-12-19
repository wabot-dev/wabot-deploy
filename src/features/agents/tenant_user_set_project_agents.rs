use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::features::agents::set_project_agents_command::{ceiling_named, SetProjectAgents};
use crate::features::agents::set_project_agents_request::SetProjectAgentsRequest;
use crate::infra::accounts::ceremonies::ASK_AGAIN;
use crate::infra::repositories::{access, projects};

/// **The project's, so an owner's.** Whoever may deploy there may not
/// decide that agents may: that is a way in, and it is asked of whoever
/// the project belongs to.
///
/// **Letting agents further in asks for the passkey again; shutting them
/// out never does.** Closing a project is what somebody does in a hurry,
/// and a door that has to be unlocked before it can be shut is the wrong
/// way round.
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
    let ceiling = ceiling_named(&asked.ceiling)?;
    let now = projects::agents_ceiling(database, &project.id)
        .await
        .map_err(|error| error.to_string())?;
    if ceiling > now && !asked.proven {
        return Err(ASK_AGAIN.into());
    }
    SetProjectAgents {
        project: &project,
        ceiling,
    }
    .run(database)
    .await
}
