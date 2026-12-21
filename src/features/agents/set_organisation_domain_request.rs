use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetOrganisationDomainRequest {
    #[description("The organisation's slug, as list_organisations gives it.")]
    #[min_length(1)]
    pub organisation: String,
    #[description("The name its console answers at: acme.example.com. It has to resolve to this node already. Empty takes the name away.")]
    #[max_length(253)]
    pub domain: String,
}
