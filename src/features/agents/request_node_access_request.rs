use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// What an agent asks for on the node itself.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct RequestNodeAccessRequest {
    #[description(
        "\"queries\" to read the node and change nothing, or \"control\" to administer it."
    )]
    #[is_in("queries", "control")]
    pub level: String,
    #[description("Why, in one sentence. The person reads it before they answer.")]
    #[min_length(1)]
    #[max_length(200)]
    pub reason: String,
}
