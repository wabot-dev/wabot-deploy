use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct KeepImagesRequest {
    #[description("How many images each service keeps, the one it runs included. Left out, the node's default.")]
    #[min(1)]
    #[max(100)]
    pub kept: Option<u32>,
}
