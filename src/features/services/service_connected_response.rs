use crate::features::services::env_applied_response::EnvAppliedResponse;
use crate::infra::deploy::UsersWritten;

/// A service holds a connection, and wants deploying to start with it.
/// A name and no more: the credential's secret is on no response.
#[derive(Debug, Clone)]
pub struct ServiceConnectedResponse {
    pub applied: EnvAppliedResponse,
    /// The database user or the bucket's key made for the service.
    pub credential: String,
    /// Whether a database's server has the user yet. `None` for a bucket,
    /// whose key works when it is made.
    pub written: Option<UsersWritten>,
    /// A connection it already had, changed, rather than a new one.
    pub changed: bool,
}
