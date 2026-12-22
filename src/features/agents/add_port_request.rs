use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// A port to open on a service, without what is a person's to say: who may
/// connect to it is the service's list, and a certificate read from files
/// is the machine's.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct AddPortRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("The port the process listens on inside the container, 1 to 65535.")]
    #[min(1)]
    #[max(65535)]
    pub container_port: u32,
    #[description("A hostname to answer HTTPS on, such as api.example.com. It has to resolve to a node of this network already. Left out, the port has no name.")]
    #[max_length(253)]
    pub hostname: Option<String>,
    #[description(
        "true to publish it as a TCP port of the node itself, on a number the node chooses."
    )]
    pub publish: Option<bool>,
    #[description("true for a certificate signed by this node instead of one ordered from a public authority: for a name no authority can reach.")]
    pub signed_here: Option<bool>,
}
