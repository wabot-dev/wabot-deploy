use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct ReadServiceLogsRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("Which copy, from 1. The first one when left out.")]
    #[min(1)]
    pub copy: Option<u32>,
    #[description("How many of the last lines. 100 when left out, 500 at most.")]
    #[min(1)]
    #[max(500)]
    pub lines: Option<u32>,
}
