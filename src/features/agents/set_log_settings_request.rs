use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetLogSettingsRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("How much of what each copy prints is kept, as a size: 50MB. Left out it stays; \"default\" is the node's own.")]
    #[max_length(20)]
    pub budget: Option<String>,
    #[description("true to stamp every line with its time as it is written, false to stop. It costs about a sixth of the history the same budget keeps, and one small process per copy.")]
    pub timestamps: Option<bool>,
}
