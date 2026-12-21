use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct DeclareNameServersRequest {
    #[description("Every name this node answers DNS as, as the whole list: ns1.example.com. What is not named is taken away. Empty, it answers as its own domain.")]
    pub names: Vec<String>,
}
