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
    pub groups: Vec<Group>,
    pub lists: Vec<SharedList>,
    /// Where its containers may connect past its own network, one
    /// destination each. Empty is nowhere; `0.0.0.0/0` is anywhere.
    pub may_connect_to: Vec<String>,
    /// The nodes it leaves through, by overlay address. Empty is each
    /// copy through the node it runs on.
    pub leaves_through: Vec<String>,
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
pub struct SharedList {
    pub name: String,
    pub lets_in: Vec<String>,
    pub used_by: Vec<String>,
}
