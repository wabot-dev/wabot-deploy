use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetRegistryNameRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The hostname the project's registry answers at, such as registry.example.com. It has to resolve to this node already. Left out, the project is pushed to under the node's own name again.")]
    #[max_length(253)]
    pub domain: Option<String>,
}
