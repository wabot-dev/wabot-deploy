use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MoveCopyRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("Which copy, by its slot, as describe_service numbers them.")]
    #[min(1)]
    pub slot: u32,
    #[description("The node to run it on, by name or id. \"here\" is the node this console is.")]
    #[min_length(1)]
    #[max_length(253)]
    pub to: String,
}
