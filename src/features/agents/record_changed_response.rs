/// A record an agent put in a zone or took out of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordChangedResponse {
    /// The record as Activity names it: its kind and its whole name.
    pub record: String,
    /// What the agent is told.
    pub say: String,
}
