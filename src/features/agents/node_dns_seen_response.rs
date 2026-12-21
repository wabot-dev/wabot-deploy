use serde::Serialize;

/// This node as a name server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NodeDnsSeenResponse {
    /// Whether DNS is turned on for it. set_node_capabilities turns it on.
    pub answers_dns: bool,
    /// Where it listens, and why not where it could not.
    pub listening: Vec<ListeningSaid>,
    /// The names it was told to answer as. Empty, it answers as its own
    /// domain.
    pub declared_names: Vec<String>,
    /// The names it answers as, and whether each leads back to it.
    pub answers_as: Vec<OwnNameSaid>,
    /// Zones no project here holds: sent by another node, or left over.
    pub zones_in_no_project: Vec<HeldZoneSaid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ListeningSaid {
    pub address: String,
    pub refused: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OwnNameSaid {
    pub name: String,
    pub addresses: Vec<String>,
    pub leads_here: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HeldZoneSaid {
    pub zone: String,
    /// The node that sent it. `None` is a zone of this node's in no project.
    pub sent_by: Option<String>,
    pub records: usize,
    pub answered_by_this_node: bool,
}
