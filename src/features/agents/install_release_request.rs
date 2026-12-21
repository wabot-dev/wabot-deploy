use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct InstallReleaseRequest {
    #[description("The release's tag, as list_releases gives it: v0.51.1.")]
    #[min_length(1)]
    #[max_length(40)]
    pub tag: String,
}
