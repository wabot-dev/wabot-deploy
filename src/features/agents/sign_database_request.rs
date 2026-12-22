use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SignDatabaseRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The database's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("true for a certificate signed by this node; false to order one from a public authority, which needs its name and its read pool's to resolve here.")]
    pub signed_here: bool,
}
