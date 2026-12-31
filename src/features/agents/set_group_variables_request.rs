use crate::domain::values::secret_recipe::SecretRecipe;

/// What to write into a shared group, what the node is to make for it
/// and what to take out of it. A value arrives here and is never handed
/// back.
#[derive(Debug, Clone, Default)]
pub struct SetGroupVariablesRequest {
    pub project: String,
    pub group: String,
    pub set: Vec<(String, String)>,
    pub generate: Vec<(String, SecretRecipe)>,
    pub unset: Vec<String>,
}
