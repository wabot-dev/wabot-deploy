use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::features::agents::set_node_agents_request::SetNodeAgentsRequest;
use crate::features::agents::set_project_agents_command::ceiling_named;
use crate::infra::accounts::ceremonies::ASK_AGAIN;
use crate::infra::agents::{door, grants};

/// What an agent may hold on the node itself: the machine, its network
/// and its organisations.
///
/// The same two rules a project's has. **Opening it further asks for the
/// passkey again and shutting it never does**, and **closing it ends what
/// was granted**, so that opening it another day revives nothing somebody
/// approved under the old answer.
pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    asked: &SetNodeAgentsRequest,
) -> Result<(), String> {
    if !node_user::belongs_here(account) || !node_user::manages_the_machine(account) {
        return Err("only an administrator of this node can do that".into());
    }
    let ceiling = ceiling_named(&asked.ceiling)?;
    if ceiling > door::node_ceiling(database).await && !asked.proven {
        return Err(ASK_AGAIN.into());
    }
    door::set_node_ceiling(database, ceiling)
        .await
        .map_err(|error| error.to_string())?;
    if ceiling.is_none() {
        grants::withdraw_on_the_node(database)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}
