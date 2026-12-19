use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::features::agents::set_agents_door_request::SetAgentsDoorRequest;
use crate::infra::agents::door;

pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    asked: SetAgentsDoorRequest,
) -> Result<(), String> {
    if !node_user::manages_the_machine(account) {
        return Err("only an administrator of this node can do that".into());
    }
    door::set_enabled(database, asked.enabled)
        .await
        .map_err(|error| error.to_string())
}
