#[derive(Debug, Clone, Default)]
pub struct SetNodeAgentsRequest {
    /// `nobody`, `queries` or `control`.
    pub ceiling: String,
    /// Whether the passkey was given with the form: asked of whoever
    /// opens the node further, never of whoever shuts it.
    pub proven: bool,
}
