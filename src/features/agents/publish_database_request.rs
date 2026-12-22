use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct PublishDatabaseRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The database's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("true to publish its primary on a TCP port of the node, false to take it back.")]
    pub published: bool,
}
