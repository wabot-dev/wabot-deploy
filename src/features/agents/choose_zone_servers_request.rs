use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct ChooseZoneServersRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The zone's domain, as list_zones gives it.")]
    #[min_length(1)]
    pub zone: String,
    #[description("Every node that answers for the zone, by id as list_nodes gives it, as the whole list. At least one, and each has to offer DNS.")]
    pub servers: Vec<String>,
}
