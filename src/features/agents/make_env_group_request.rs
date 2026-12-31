use crate::domain::values::secret_recipe::SecretRecipe;

/// A shared group of variables to make, with what it starts with and
/// what the node is to make for it.
#[derive(Debug, Clone, Default)]
pub struct MakeEnvGroupRequest {
    pub project: String,
    pub name: String,
    pub set: Vec<(String, String)>,
    pub generate: Vec<(String, SecretRecipe)>,
}
