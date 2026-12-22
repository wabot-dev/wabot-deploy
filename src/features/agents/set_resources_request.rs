use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// The three ceilings as sizes somebody would type. What is left out stays
/// as it is.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetResourcesRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("The memory ceiling, as a size: 256MB, 1GB. A managed database or store takes one of the sizes on offer.")]
    #[max_length(20)]
    pub memory: Option<String>,
    #[description("The CPU ceiling in cores: 0.5, 1, 2.")]
    #[max_length(20)]
    pub cpu: Option<String>,
    #[description(
        "The disk ceiling, as a size: 5GB. \"none\" lifts it, which a store does not allow."
    )]
    #[max_length(20)]
    pub disk: Option<String>,
}
