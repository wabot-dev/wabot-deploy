use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetWantedVersionRequest {
    #[description("The node's id, as list_nodes gives it.")]
    #[min_length(1)]
    pub node: String,
    #[description("The release it should be on, as a version: 0.51.1. Left out, nothing is asked of it any more.")]
    #[max_length(40)]
    pub version: Option<String>,
}
