/// A record to remove, and whether the person in front of the agent has
/// agreed to it.
#[derive(Debug, Clone, Default)]
pub struct ActOnRecordRequest {
    pub project: String,
    pub zone: String,
    pub record: String,
    pub confirmed: bool,
}
