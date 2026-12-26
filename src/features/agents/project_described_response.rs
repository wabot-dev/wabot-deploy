use serde::Serialize;

/// What a project holds beside its services: what they share, where its
/// images are pushed, who may reach that, and where it may connect.
///
/// **No value of any variable is here**, as nowhere: a group is its name,
/// the names it sets and who takes it. Who is in the project is not here
/// either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectDescribedResponse {
    pub project: String,
    pub name: String,
    /// The name its registry answers at. `None` is the node's own.
    pub registry: Option<String>,
    /// Who may reach its registry. Empty is nobody.
    pub registry_lets_in: Vec<String>,
    /// The same list, each entry as written with its note: what
    /// `set_registry_allowlist` replaces.
    pub registry_entries: Vec<String>,
    pub groups: Vec<Group>,
    pub lists: Vec<SharedList>,
    /// Where its containers may connect past its own network, one
    /// destination each. Empty is nowhere; `0.0.0.0/0` is anywhere.
    pub may_connect_to: Vec<String>,
    /// The nodes it leaves through, by overlay address. Empty is each
    /// copy through the node it runs on. `nodes` says which they are.
    pub leaves_through: Vec<String>,
    /// The nodes that agreed to carry something of this one's, this one
    /// included: what `on`, `to` and `exits` may name. One that agreed to
    /// nothing is not here.
    pub nodes: Vec<Offered>,
    /// What is a person's to change, and where.
    pub in_the_console: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub name: String,
    pub variables: Vec<String>,
    pub taken_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offered {
    pub node: String,
    pub name: String,
    pub this_node: bool,
    /// It runs a service's copies: `create_service`, `set_copies`,
    /// `move_copy`.
    pub runs_services: bool,
    /// It keeps data: `create_database`, `create_store`, and the copies
    /// of either.
    pub keeps_data: bool,
    /// It carries this node's projects to the internet: what
    /// `set_project_exits` may name.
    pub may_be_an_exit: bool,
    /// This project leaves through it now.
    pub is_an_exit: bool,
    /// Being taken out of service: what runs there is being moved off.
    pub draining: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SharedList {
    pub name: String,
    pub lets_in: Vec<String>,
    /// Each entry as written with its note: what `set_shared_list`
    /// replaces.
    pub entries: Vec<String>,
    pub used_by: Vec<String>,
}
