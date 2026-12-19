use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeServiceRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("What the service is called. Its slug is derived from it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub name: String,
    #[description("The image to run, as a reference: registry/repository:tag. Empty to wait for a first push.")]
    pub image: Option<String>,
}
