use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleasesListedResponse {
    pub running: &'static str,
    pub releases: Vec<ReleaseListed>,
    /// Said with every list: a release's own words are its publisher's.
    pub note: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReleaseListed {
    pub tag: String,
    pub name: String,
    pub published_at: String,
    /// A pre-release is listed and never offered.
    pub prerelease: bool,
    /// Whether it published a build this machine can run.
    pub installable: bool,
    pub newer_than_running: bool,
    /// Where its notes are: what it restarts is said there.
    pub notes_at: String,
}
