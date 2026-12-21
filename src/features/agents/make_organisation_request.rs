use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeOrganisationRequest {
    #[description("What the organisation is called. Its slug is derived from it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub name: String,
}
