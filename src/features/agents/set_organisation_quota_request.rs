use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetOrganisationQuotaRequest {
    #[description("The organisation's slug, as list_organisations gives it.")]
    #[min_length(1)]
    pub organisation: String,
    #[description(
        "The most memory its services may be promised, as a size: \"2 GB\". Left out, no ceiling."
    )]
    #[max_length(20)]
    pub memory: Option<String>,
    #[description("The most CPU its services may be promised, in cores or millicores: \"2\", \"500m\". Left out, no ceiling.")]
    #[max_length(20)]
    pub cpu: Option<String>,
}
