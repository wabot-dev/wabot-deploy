use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetOrganisationListRequest {
    #[description("The organisation's slug, as list_organisations gives it.")]
    #[min_length(1)]
    pub organisation: String,
    #[description("Who may reach its console, as addresses or ranges. Everyone is the two entries 0.0.0.0/0 and ::/0. Empty is nobody.")]
    pub allowlist: Vec<String>,
}
