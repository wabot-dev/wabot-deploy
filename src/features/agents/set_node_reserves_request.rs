use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// Both reserves at once, as the form saves them: what is left out is
/// lifted, never left as it was.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct SetNodeReservesRequest {
    #[description("Memory kept back from services, as a size: \"512 MB\", \"1 GB\". Left out, no memory is kept back.")]
    #[max_length(20)]
    pub memory: Option<String>,
    #[description("CPU kept back from services, in cores or millicores: \"0.5\", \"500m\". Left out, none is kept back.")]
    #[max_length(20)]
    pub cpu: Option<String>,
}
