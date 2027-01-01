use crate::domain::entities::database_user::DatabaseUser;
use crate::infra::deploy::UsersWritten;

/// The user as the row has it, and whether the server has it yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseUserCreatedResponse {
    pub user: DatabaseUser,
    pub written: UsersWritten,
}
