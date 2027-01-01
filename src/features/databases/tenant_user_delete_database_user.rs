use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::database_user::DatabaseUser;
use crate::domain::entities::service::Service;
use crate::features::databases::delete_database_user_command::DeleteDatabaseUser;
use crate::infra::deploy::{Deployer, UsersWritten};

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    service: &Service,
    user: &DatabaseUser,
) -> Result<UsersWritten, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to delete".into());
    }
    DeleteDatabaseUser {
        service,
        user,
        with_its_connection: false,
    }
    .run(database, deployer)
    .await
}
