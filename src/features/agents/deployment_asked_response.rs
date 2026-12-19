/// A deployment an agent may queue, which its door then does: a
/// deployment outlives the call that asked for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentAskedResponse {
    pub service_id: String,
    /// The release to keep running, when the change was not to the image.
    pub release_id: Option<String>,
    /// Start every copy again even when nothing about it changed: what
    /// the console's Deploy button means.
    pub afresh: bool,
    pub say: String,
}
