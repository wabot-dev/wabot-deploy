/// A connection for a service to hold, as an agent asked for it: the
/// variables already read out of its `KEY=field` lines by the door.
#[derive(Debug, Clone, Default)]
pub struct MakeConnectionRequest {
    pub project: String,
    pub service: String,
    pub to: String,
    pub bucket: Option<String>,
    pub access: String,
    pub variables: Vec<(String, String)>,
}
