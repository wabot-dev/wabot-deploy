use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetTrackingRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("The tag a push has to carry to count for this service, such as main. Left out it stays; \"*\" is any tag.")]
    #[max_length(128)]
    pub tag: Option<String>,
    #[description("true for a push to be deployed on its own, false for it to wait for somebody.")]
    pub auto_deploy: Option<bool>,
}
