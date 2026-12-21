use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeZoneRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The domain the zone is for: example.com.")]
    #[min_length(1)]
    #[max_length(253)]
    pub name: String,
}
