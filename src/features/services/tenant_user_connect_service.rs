use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::services::connect_service_command::ConnectService;
use crate::features::services::connect_service_request::ConnectServiceRequest;
use crate::features::services::service_connected_response::ServiceConnectedResponse;
use crate::infra::deploy::Deployer;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    project: &Project,
    service: &Service,
    asked: &ConnectServiceRequest,
) -> Result<ServiceConnectedResponse, String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to connect".into());
    }
    ConnectService {
        project,
        service,
        asked,
    }
    .run(database, deployer)
    .await
}
