/// A service to change, and whether the person in front of the agent has
/// agreed to it.
#[derive(Debug, Clone, Default)]
pub struct ActOnServiceRequest {
    pub project: String,
    pub service: String,
    pub confirmed: bool,
}
