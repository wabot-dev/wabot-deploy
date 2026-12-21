use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// One zone of one project, by the names their pages have.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct ZoneNamedRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The zone's domain, as list_zones gives it: example.com.")]
    #[min_length(1)]
    pub zone: String,
}
