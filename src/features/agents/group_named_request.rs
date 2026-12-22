use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct GroupNamedRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The shared group's name, as describe_project gives it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub group: String,
}
