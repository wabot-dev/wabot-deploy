use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PeopleListedResponse {
    pub people: Vec<PersonListed>,
    /// Said with every list: who is let in is decided in the console.
    pub note: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonListed {
    pub username: String,
    /// `admin` or `member`, of the node or of their organisation.
    pub role: &'static str,
    /// The organisation they belong to. `None` is the node's own people.
    pub organisation: Option<String>,
}
