use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::features::agents::set_agents_door_request::SetAgentsDoorRequest;
use crate::infra::agents::door;
use crate::infra::deploy::Deployer;

/// Whether this node answers agents, and whether Anthropic's addresses
/// are let in to the paths an agent's client calls. The second is who may
/// knock, which the edge reads with its routes.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    asked: SetAgentsDoorRequest,
) -> Result<(), String> {
    if !node_user::manages_the_machine(account) {
        return Err("only an administrator of this node can do that".into());
    }
    door::set_enabled(database, asked.enabled)
        .await
        .map_err(|error| error.to_string())?;
    door::set_admits_anthropic(database, asked.admit_anthropic)
        .await
        .map_err(|error| error.to_string())?;
    deployer.sync_routes().await;
    Ok(())
}
