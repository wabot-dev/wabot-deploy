use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct BucketNamedRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The store's slug, as list_services gives it.")]
    #[min_length(1)]
    pub store: String,
    #[description("The bucket's name, as list_buckets gives it.")]
    #[min_length(1)]
    #[max_length(63)]
    pub bucket: String,
}
