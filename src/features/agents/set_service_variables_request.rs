use crate::domain::values::secret_recipe::SecretRecipe;

/// Variables to write on a service, ones for the node to make and names
/// to take off it. Read by the door out of what the agent sent; a value
/// is carried in and never back, and one the node makes is not here at
/// all.
#[derive(Debug, Clone, Default)]
pub struct SetServiceVariablesRequest {
    pub project: String,
    pub service: String,
    pub set: Vec<(String, String)>,
    pub generate: Vec<(String, SecretRecipe)>,
    pub unset: Vec<String>,
}
