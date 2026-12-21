use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct AskNodeRequest {
    #[description("The node's id, as list_nodes gives it.")]
    #[min_length(1)]
    pub node: String,
    #[description("\"restart\" to restart its wabot-deploy service, or \"back_up\" to have it take a backup now.")]
    #[is_in("restart", "back_up")]
    pub action: String,
}
