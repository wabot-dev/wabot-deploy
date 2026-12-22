use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetCopiesRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("How many copies of it run, 1 to 16.")]
    #[min(1)]
    #[max(16)]
    pub copies: u32,
    #[description("Where copies this adds go: a node's name or id, or \"anywhere\" for wherever there is room. Left out, this node.")]
    #[max_length(253)]
    pub on: Option<String>,
}
