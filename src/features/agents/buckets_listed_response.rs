use serde::Serialize;

/// A store's buckets. **No key's secret is here, and no field for one**:
/// a key is its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BucketsListedResponse {
    pub project: String,
    pub store: String,
    /// The name the store answers at; each bucket is a name under it.
    pub domain: Option<String>,
    /// What its buckets may hold together.
    pub disk_bytes: Option<u64>,
    /// What their maximums add up to.
    pub reserved_bytes: u64,
    pub buckets: Vec<Held>,
    pub in_the_console: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Held {
    pub bucket: String,
    pub max_size_bytes: u64,
    /// What the running store last counted. `None` until it has.
    pub objects: Option<u64>,
    pub bytes: Option<u64>,
    pub public: bool,
    pub public_hostname: Option<String>,
    pub expire_days: Option<u32>,
    pub abort_uploads_days: Option<u32>,
    /// The pages that may reach it from a browser.
    pub cors_origins: Vec<String>,
    /// Its keys, by name.
    pub keys: Vec<String>,
}
