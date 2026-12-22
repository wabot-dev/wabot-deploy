use serde::Serialize;

/// How a service held up, a day at a time, as its Stability tab judges
/// it: each thing it is judged on, what the day was called and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StabilityDescribedResponse {
    /// Said with every answer that carries what a service printed.
    pub note: &'static str,
    pub project: String,
    pub service: String,
    /// Oldest first. Days are UTC, and so is every time of day.
    pub days: Vec<DayJudged>,
    /// Nodes running a copy whose history could not be fetched, each
    /// with why: what they hold is missing from the days above.
    pub unreachable: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DayJudged {
    pub day: String,
    pub judged: Vec<Judged>,
    pub deploys: u32,
    pub crashes: u32,
    pub oom_kills: u32,
    pub minutes_at_cpu_ceiling: u32,
    pub minutes_unmeasured: u32,
    pub backups_failed: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Judged {
    /// `availability`, `memory`, `cpu`, `network`, `disk`, `backups` or
    /// `replicas`.
    pub what: &'static str,
    /// `good`, `attention`, `incident` or `no data`.
    pub state: &'static str,
    pub why: String,
}
