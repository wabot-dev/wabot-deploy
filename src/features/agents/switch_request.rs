use serde::{Deserialize, Serialize};
use wabot::prelude::*;

#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SwitchRequest {
    #[description("true to turn it on, false to turn it off.")]
    pub on: bool,
}
