use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// The whole answer at once, as the form saves it.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetNodeCapabilitiesRequest {
    #[description("Everything this node offers the network's other nodes, as the whole list: any of host, edge, store, manage, dns, exit. What is not named is turned off.")]
    pub provides: Vec<String>,
    #[description("Whether projects and services are made on this node. false is refused while it still owns one.")]
    pub owns: bool,
}
