use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::connection::Connection;
use crate::domain::entities::service::Service;
use crate::features::services::disconnect_service_command::DisconnectService;
use crate::features::services::env_applied_response::EnvAppliedResponse;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    service: &Service,
    connection: &Connection,
) -> Result<EnvAppliedResponse, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to disconnect".into());
    }
    DisconnectService {
        service,
        connection,
    }
    .run(database, deployer)
    .await
}
