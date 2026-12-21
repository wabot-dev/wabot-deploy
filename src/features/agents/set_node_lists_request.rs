use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// The three lists at once, as the form saves them.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetNodeListsRequest {
    #[description("Who may reach the console, as addresses or ranges: 203.0.113.5, 198.51.100.0/24. Everyone is the two entries 0.0.0.0/0 and ::/0. Empty is nobody.")]
    pub console: Vec<String>,
    #[description("Who may reach the registry under the node's name, the same way.")]
    pub registry: Vec<String>,
    #[description("Who may reach SSH, the same way.")]
    pub ssh: Vec<String>,
}
