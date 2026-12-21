use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct RecordNamedRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The zone's domain, as list_zones gives it: example.com.")]
    #[min_length(1)]
    pub zone: String,
    #[description("The record's id, as describe_zone gives it.")]
    #[min_length(1)]
    pub record: String,
}
