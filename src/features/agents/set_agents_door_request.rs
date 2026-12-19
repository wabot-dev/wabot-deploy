#[derive(Debug, Clone, Copy, Default)]
pub struct SetAgentsDoorRequest {
    /// Whether this node answers agents at all.
    pub enabled: bool,
}
