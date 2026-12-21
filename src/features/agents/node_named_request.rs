use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct NodeNamedRequest {
    #[description("The node's id, as list_nodes gives it.")]
    #[min_length(1)]
    pub node: String,
}
