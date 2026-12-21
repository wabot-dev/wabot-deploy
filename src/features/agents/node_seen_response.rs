use serde::Serialize;

/// The machine an agent is connected to, as its administrator sees it at
/// a glance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeSeenResponse {
    pub node: String,
    pub name: String,
    pub version: &'static str,
    /// The name its console answers at. `None` is a node with no domain.
    pub domain: Option<String>,
    /// What it offers the network's other nodes: `host`, `edge`, `dns`…
    pub provides: Vec<&'static str>,
    /// Whether projects and services are made here, or only run here.
    pub owns: bool,
    /// Whether it orders certificates from a public authority.
    pub acme: bool,
    pub nodes_in_the_network: usize,
    pub organisations: usize,
}
