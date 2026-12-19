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
    pub auto_deploy: bool,
    pub copies: Vec<Copy>,
    pub ports: Vec<Opened>,
    pub redirects: Vec<String>,
    pub variables: Vec<Variable>,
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
    pub container_port: u16,
    pub hostname: Option<String>,
    pub published_port: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Variable {
    pub name: String,
    /// `service` for one set on the service itself, or the name of the
    /// shared group it comes from.
    pub from: String,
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
