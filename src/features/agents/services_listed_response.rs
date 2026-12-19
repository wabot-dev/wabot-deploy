use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServicesListedResponse {
    pub project: String,
    /// Said with every answer that carries what a service printed.
    pub note: &'static str,
    pub services: Vec<Listed>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listed {
    pub service: String,
    pub name: String,
    /// `container`, or the engine of a database or a store.
    pub kind: &'static str,
    pub image: String,
    /// What somebody asked for: `running` or `stopped`.
    pub wanted: &'static str,
    pub copies: usize,
    /// Why its last deployment or a copy of it failed, when one did.
    pub failing: Option<String>,
}
