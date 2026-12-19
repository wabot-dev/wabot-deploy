use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// One service of one project, by the names their pages have.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct ServiceNamedRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
}
