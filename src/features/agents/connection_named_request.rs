use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// One connection of a service, by what it is to.
#[derive(Debug, Deserialize, Serialize, Validate)]
pub struct ConnectionNamedRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service that holds the connection.")]
    #[min_length(1)]
    pub service: String,
    #[description(
        "The slug of the database or the store it is connected to, as describe_service lists it."
    )]
    #[min_length(1)]
    pub from: String,
    #[description("The bucket, when it is a store.")]
    pub bucket: Option<String>,
}
