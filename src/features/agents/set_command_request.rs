use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// What a service's container runs, as Docker's two halves, both at once
/// as the form saves them. An empty string from a model is one it left
/// out, so "the image's own" is said by leaving a half out.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetCommandRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description(
        "The entrypoint, as a command line: /bin/server --flag. Left out, the image's own."
    )]
    #[max_length(2000)]
    pub entrypoint: Option<String>,
    #[description("The command, as a command line: serve --port 8080. Left out, the image's own.")]
    #[max_length(2000)]
    pub command: Option<String>,
}
