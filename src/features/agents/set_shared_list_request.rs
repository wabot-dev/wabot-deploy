use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetSharedListRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The shared list's name, as describe_project gives it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub list: String,
    #[description("Who it lets in, as the whole list: each entry an address or a range, then an optional note, such as \"203.0.113.0/24 the office\". Everyone is the two entries 0.0.0.0/0 and ::/0. Empty is nobody. describe_project gives the list it has as entries.")]
    pub lets_in: Vec<String>,
}
