use serde::Serialize;

use crate::features::agents::zones_listed_response::NameServerSaid;

/// A zone as somebody debugging a name needs it: what it answers, who
/// answers for it, and whether the world is sent there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZoneDescribedResponse {
    pub project: String,
    pub zone: String,
    pub serial: u32,
    pub answered_by_this_node: bool,
    /// Why not, when it is not, and whose it is to change.
    pub unanswered_because: Option<&'static str>,
    /// What its registrar has to list for anybody to ask these servers.
    pub name_servers: Vec<NameServerSaid>,
    /// What the registrar listed when it was last asked. `None` is never
    /// asked: check_delegation asks.
    pub delegation: Option<DelegationSaid>,
    pub records: Vec<RecordSaid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DelegationSaid {
    /// `here`: the registrar lists exactly these name servers. `partly`:
    /// some of them, or them and others. `elsewhere`: none of them.
    /// `unregistered`: nobody has heard of the domain. `unknown`: the
    /// question could not be answered.
    pub status: &'static str,
    pub registrar_lists: Vec<String>,
    pub why_unknown: Option<String>,
    pub checked_seconds_ago: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordSaid {
    /// What remove_record takes.
    pub record: String,
    pub name: String,
    pub fqdn: String,
    pub kind: &'static str,
    pub value: String,
    pub priority: Option<u16>,
    pub ttl: u32,
}
