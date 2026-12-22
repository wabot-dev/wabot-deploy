/// A shared group of variables to make, with what it starts with.
#[derive(Debug, Clone, Default)]
pub struct MakeEnvGroupRequest {
    pub project: String,
    pub name: String,
    pub set: Vec<(String, String)>,
}
