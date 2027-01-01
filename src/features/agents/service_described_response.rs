use serde::Serialize;

/// A service as somebody debugging it needs it: what it is told to run,
/// where, what reaches it and what happened to it lately.
///
/// **No value of any variable is here, and there is no field for one.**
/// What is set is answered by name, with where each name comes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServiceDescribedResponse {
    /// Said with every answer that carries what a service printed.
    pub note: &'static str,
    pub project: String,
    pub service: String,
    pub name: String,
    pub kind: &'static str,
    pub image: String,
    pub wanted: &'static str,
    pub failing: Option<String>,
    pub entrypoint: Option<String>,
    pub command: Option<String>,
    pub memory_bytes: Option<u64>,
    pub cpu_millicores: Option<u32>,
    pub disk_bytes: Option<u64>,
    pub track_tag: Option<String>,
    pub auto_deploy: bool,
    pub log_budget_bytes: Option<u64>,
    pub log_timestamps: bool,
    pub copies: Vec<Copy>,
    pub ports: Vec<Opened>,
    pub redirects: Vec<Redirected>,
    pub volumes: Vec<Kept>,
    /// Every address and range that may connect: its own list and the
    /// shared lists it takes, together. Empty is nobody.
    pub lets_in: Vec<String>,
    /// Its own list, each entry as written with its note: what
    /// `set_service_allowlist` replaces.
    pub own_list: Vec<String>,
    /// The shared lists it takes beside its own, by name.
    pub shared_lists: Vec<String>,
    /// The shared groups it takes variables from, by name.
    pub groups: Vec<String>,
    /// What it holds of a database or a bucket of its project: which, as
    /// whom, and the variables that take its facts. What `connect_service`
    /// makes and `disconnect_service` takes away.
    pub connections: Vec<Connected>,
    pub variables: Vec<Variable>,
    pub revisions: Vec<Revised>,
    pub releases: Vec<Released>,
    pub events: Vec<Happened>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Copy {
    pub slot: u32,
    /// The node running it, by id. `None` is the node this was asked of.
    pub node: Option<String>,
    pub address: Option<String>,
    pub failing: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Opened {
    pub port: String,
    pub container_port: u16,
    pub hostname: Option<String>,
    pub published_port: Option<u16>,
    /// The nodes chosen to answer for the hostname, by name. Empty is
    /// whichever node the name resolves to.
    pub answered_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Redirected {
    pub hostname: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub volume: String,
    pub name: String,
    pub path: String,
}

/// A state its variables were in, to go back to. **The names and never
/// the values**, as everywhere.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Revised {
    pub revision: String,
    pub seconds_ago: i64,
    pub reason: String,
    pub names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Variable {
    pub name: String,
    /// `service` for one set on the service itself, the name of the
    /// shared group it comes from, or `connection to` what it is to.
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Connected {
    /// The database or the store, by slug.
    pub to: String,
    pub bucket: Option<String>,
    /// The database's user or the bucket's key made for this service.
    pub as_whom: Option<String>,
    /// `read`, `write` or `all`.
    pub access: Option<String>,
    pub variables: Vec<Taken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Taken {
    pub name: String,
    /// The fact of what it is connected to that the variable is set to.
    pub takes: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Released {
    pub release: String,
    pub reference: String,
    pub source: &'static str,
    pub seconds_ago: i64,
    pub deployed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Happened {
    pub what: &'static str,
    pub seconds_ago: i64,
    pub exit_code: Option<i64>,
    pub detail: Option<String>,
}
