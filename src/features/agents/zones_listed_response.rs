use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZonesListedResponse {
    pub project: String,
    /// Whether the node asked answers DNS at all. Its operator turns that
    /// on, and until then no zone made here is answered by it.
    pub this_node_answers_dns: bool,
    pub zones: Vec<ZoneListed>,
    /// What a registrar is told for a zone made now, before one is.
    pub name_servers_for_a_new_zone: Vec<NameServerSaid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZoneListed {
    pub zone: String,
    pub records: usize,
    /// Whether the node asked answers for it. Another node may, and this
    /// one not.
    pub answered_by_this_node: bool,
}

/// A name somebody types at their registrar, and where it leads now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NameServerSaid {
    pub name: String,
    pub addresses: Vec<String>,
}
