use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct NameDatabaseRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The database's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("The hostname clients reach it at, such as db.example.com.")]
    #[min_length(1)]
    #[max_length(253)]
    pub hostname: String,
}
