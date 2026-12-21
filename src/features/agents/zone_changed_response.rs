/// A zone an agent made or deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneChangedResponse {
    /// The domain as the zone has it, which is not always as it was typed.
    pub zone: String,
    /// What the agent is told.
    pub say: String,
}
