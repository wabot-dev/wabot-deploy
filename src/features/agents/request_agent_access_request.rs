use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// What an agent asks for on a project.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct RequestAgentAccessRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description(
        "\"queries\" to read and change nothing, or \"control\" to deploy and change services."
    )]
    #[is_in("queries", "control")]
    pub level: String,
    #[description("Why, in one sentence. The person reads it before they answer.")]
    #[min_length(1)]
    #[max_length(200)]
    pub reason: String,
}
