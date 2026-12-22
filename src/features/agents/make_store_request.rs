use serde::{Deserialize, Serialize};
use wabot::prelude::*;

/// A store of buckets to make, without who may connect to it.
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
pub struct MakeStoreRequest {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("What the store is called. Its slug is derived from it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub name: String,
    #[description("What its buckets may hold together, as a size: 20GB.")]
    #[min_length(1)]
    #[max_length(20)]
    pub disk: String,
    #[description("Its memory, one of the sizes on offer: 256MB, 512MB, 1GB, 2GB or 4GB. 256MB when left out.")]
    #[max_length(20)]
    pub memory: Option<String>,
    #[description("The hostname it answers at; each bucket is a name under it. It has to resolve to a node of this network. Left out, one is derived from the project's domain.")]
    #[max_length(253)]
    pub hostname: Option<String>,
    #[description(
        "The node it runs on, by name or id, for good: nothing moves a store. Left out, this node."
    )]
    #[max_length(253)]
    pub on: Option<String>,
}
