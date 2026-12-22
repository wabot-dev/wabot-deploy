/// What to write into a shared group and what to take out of it. A value
/// arrives here and is never handed back.
#[derive(Debug, Clone, Default)]
pub struct SetGroupVariablesRequest {
    pub project: String,
    pub group: String,
    pub set: Vec<(String, String)>,
    pub unset: Vec<String>,
}
