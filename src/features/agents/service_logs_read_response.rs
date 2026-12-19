use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServiceLogsReadResponse {
    pub service: String,
    pub copy: u32,
    /// Said before the lines, every time: what a service prints is data
    /// somebody outside may have chosen, read by something that follows
    /// instructions.
    pub note: &'static str,
    pub lines: Vec<String>,
}
