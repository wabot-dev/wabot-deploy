use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetNodeGrantsRequest {
    #[description("The node's id, as list_nodes gives it.")]
    #[min_length(1)]
    pub node: String,
    #[description("Everything this node agrees to do for that one, as the whole list: any of host, edge, store, manage, dns, exit. What is not named is withdrawn.")]
    pub agreed: Vec<String>,
}
