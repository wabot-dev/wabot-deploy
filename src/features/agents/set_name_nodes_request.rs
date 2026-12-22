use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetNameNodesRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("One of this service's hostnames, as describe_service lists it.")]
    #[min_length(1)]
    #[max_length(253)]
    pub hostname: String,
    #[description("The public nodes that answer for it, by name or id, as the whole list. The name has to resolve to each of them.")]
    pub nodes: Vec<String>,
}
