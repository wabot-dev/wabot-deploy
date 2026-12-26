use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetProjectExitsRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The nodes it leaves for the internet through, by name or id, as the whole list: describe_project marks the ones that agreed to be an exit. Empty is each copy through the node it runs on.")]
    pub exits: Vec<String>,
}
