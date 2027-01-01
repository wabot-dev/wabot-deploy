/// A user to make on a managed database: what a person calls it and what
/// it may do there.
#[derive(Debug, Clone, Default)]
pub struct CreateDatabaseUserRequest {
    pub name: String,
    /// `read`, `write` or `all`.
    pub access: String,
}
