use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeSharedListRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("What the list is called, such as office. Letters, digits and dashes.")]
    #[min_length(1)]
    #[max_length(60)]
    pub name: String,
    #[description("Who it lets in, as the whole list: each entry an address or a range, then an optional note, such as \"203.0.113.0/24 the office\". Everyone is the two entries 0.0.0.0/0 and ::/0. Empty is nobody.")]
    pub lets_in: Vec<String>,
}
