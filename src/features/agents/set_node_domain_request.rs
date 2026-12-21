use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetNodeDomainRequest {
    #[description("The name this node's console answers at: node.example.com. It has to resolve to this node already. Empty takes the name away.")]
    #[max_length(253)]
    pub domain: String,
}
