use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct PutRedirectRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("The hostname to send elsewhere, such as www.example.com. It has to resolve to a node of this network already.")]
    #[min_length(1)]
    #[max_length(253)]
    pub hostname: String,
    #[description("Where it goes: one of this service's own hostnames.")]
    #[min_length(1)]
    #[max_length(253)]
    pub to: String,
}
