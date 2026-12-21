/// A zone to change, and whether the person in front of the agent has
/// agreed to it.
#[derive(Debug, Clone, Default)]
pub struct ActOnZoneRequest {
    pub project: String,
    pub zone: String,
    pub confirmed: bool,
}
