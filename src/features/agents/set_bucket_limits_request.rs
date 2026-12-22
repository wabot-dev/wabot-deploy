use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// How much a bucket may hold and how long it keeps things. Which pages
/// may reach it from a browser is not here: that stays as it is.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetBucketLimitsRequest {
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
    #[description("The most it may hold, as a size: 5GB. Left out it stays.")]
    #[max_length(20)]
    pub max_size: Option<String>,
    #[description(
        "Delete what it holds after this many days. 0 keeps things for ever. Left out it stays."
    )]
    #[max(36500)]
    pub expire_days: Option<u32>,
    #[description(
        "Drop an upload left unfinished after this many days. 0 never does. Left out it stays."
    )]
    #[max(36500)]
    pub abort_uploads_days: Option<u32>,
}
