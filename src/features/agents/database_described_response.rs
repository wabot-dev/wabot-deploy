use serde::Serialize;

/// What a managed database is beyond what `describe_service` says of any
/// service: its engine, how it is reached and what it can be brought
/// back to.
///
/// **Its user, its password and its address with them are not here**,
/// and there is no field for one: a person reads them in the console.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DatabaseDescribedResponse {
    pub project: String,
    pub service: String,
    pub engine: &'static str,
    pub version: String,
    /// `store` keeps what it holds; `cache` may lose it.
    pub mode: &'static str,
    /// The name clients reach it at, which its certificate carries.
    pub name: Option<String>,
    /// The node's port its primary is published on, when it is.
    pub published_port: Option<u16>,
    /// `acme` for a public authority, `self_signed` for this node, `file`
    /// for files on the node.
    pub certificate: &'static str,
    pub certificate_failing: Option<String>,
    /// The addresses and ranges its list lets in. Empty is nobody.
    pub lets_in: Vec<String>,
    /// Which copy accepts writes, by slot.
    pub primary_slot: u32,
    /// The node its primary runs on, when that is not this one.
    pub primary_on: Option<String>,
    /// What `restore_copy` could reach, in a sentence.
    pub restorable: String,
    pub in_the_console: String,
}
