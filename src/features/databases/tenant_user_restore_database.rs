use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::service::Service;
use crate::features::databases::restore_database_command::RestoreDatabase;
use crate::infra::backup::Restored;
use crate::infra::config::Config;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &Arc<SqliteDatabase>,
    config: &Config,
    deployer: &Deployer,
    account: &Account,
    service: &Service,
    at: &str,
    into: &str,
) -> Result<Restored, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to restore".into());
    }

    RestoreDatabase { service, at, into }
        .run(database, config, deployer)
        .await
}
