use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct OrganisationNamedRequest {
    #[description("The organisation's slug, as list_organisations gives it.")]
    #[min_length(1)]
    pub organisation: String,
}
