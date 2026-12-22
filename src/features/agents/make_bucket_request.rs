use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeBucketRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The store's slug, as list_services gives it.")]
    #[min_length(1)]
    pub store: String,
    #[description("The bucket's name: lowercase letters, digits and dashes.")]
    #[min_length(1)]
    #[max_length(63)]
    pub name: String,
    #[description("The most it may hold, as a size: 5GB.")]
    #[min_length(1)]
    #[max_length(20)]
    pub max_size: String,
}
