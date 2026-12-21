use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodesListedResponse {
    pub nodes: Vec<NodeListed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeListed {
    pub node: String,
    pub name: String,
    pub this_node: bool,
    /// `public` is reachable from the internet; `private` is reached
    /// across the overlay.
    pub kind: &'static str,
    pub endpoint: Option<String>,
    pub overlay_address: Option<String>,
    /// The release it said it runs. `None` is a node that never said.
    pub version: Option<String>,
    /// `None` for this node, and for one never heard from.
    pub last_seen_seconds_ago: Option<i64>,
    /// What it lets this node ask of it.
    pub allows: Vec<&'static str>,
    /// Being taken out of service since, in seconds.
    pub draining_for_seconds: Option<i64>,
}
