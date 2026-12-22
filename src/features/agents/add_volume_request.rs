use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct AddVolumeRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("Where the directory appears inside the container, such as /var/lib/data.")]
    #[min_length(1)]
    #[max_length(400)]
    pub path: String,
    #[description("What to call it. Left out, the last part of the path.")]
    #[max_length(60)]
    pub name: Option<String>,
}
