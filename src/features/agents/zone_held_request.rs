use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct ZoneHeldRequest {
    #[description("The domain of a zone no project here holds, as describe_node_dns lists it.")]
    #[min_length(1)]
    pub zone: String,
}
