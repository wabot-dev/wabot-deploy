#[derive(Debug, Clone, Copy, Default)]
pub struct SetAgentsDoorRequest {
    /// Whether this node answers agents at all.
    pub enabled: bool,
    /// Whether Anthropic's addresses are let in to the agents' paths
    /// beside whoever the console's own list admits.
    pub admit_anthropic: bool,
}
