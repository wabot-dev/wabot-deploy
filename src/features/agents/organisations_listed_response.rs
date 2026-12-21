use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrganisationsListedResponse {
    pub organisations: Vec<OrganisationListed>,
}

/// A ceiling that is `None` is no ceiling on that resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrganisationListed {
    pub organisation: String,
    pub name: String,
    /// What its console answers at.
    pub domain: Option<String>,
    pub memory_bytes: Option<u64>,
    pub cpu_millicores: Option<u32>,
    pub disk_bytes: Option<u64>,
}
