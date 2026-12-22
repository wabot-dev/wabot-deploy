use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;

/// A shared group was written, and every running service that takes it
/// wants deploying again with what it holds now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupChangedResponse {
    pub group: String,
    pub say: String,
    pub redeploy: Vec<DeploymentAskedResponse>,
}
