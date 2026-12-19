/// Variables to write on a service and names to take off it. Read by the
/// door out of what the agent sent; a value is carried in and never back.
#[derive(Debug, Clone, Default)]
pub struct SetServiceVariablesRequest {
    pub project: String,
    pub service: String,
    pub set: Vec<(String, String)>,
    pub unset: Vec<String>,
}
