use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct TakeSharedListsRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("The shared lists this service takes beside its own, by name, as the whole list: describe_project gives the ones the project has. Empty takes none.")]
    pub lists: Vec<String>,
}
