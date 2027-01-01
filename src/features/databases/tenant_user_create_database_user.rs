use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::database_user::Access;
use crate::domain::entities::service::Service;
use crate::features::databases::create_database_user_command::{CreateDatabaseUser, Named};
use crate::features::databases::create_database_user_request::CreateDatabaseUserRequest;
use crate::features::databases::database_user_created_response::DatabaseUserCreatedResponse;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    service: &Service,
    asked: &CreateDatabaseUserRequest,
) -> Result<DatabaseUserCreatedResponse, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to make".into());
    }
    let Some(access) = Access::parse(&asked.access) else {
        return Err("A user reads, writes, or has everything in the database.".into());
    };
    CreateDatabaseUser {
        service,
        named: Named::ByAPerson(&asked.name),
        access,
    }
    .run(database, deployer)
    .await
}
