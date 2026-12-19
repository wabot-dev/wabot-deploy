/// What a project lets agents hold, from now on.
#[derive(Debug, Clone, Default)]
pub struct SetProjectAgentsRequest {
    /// The project's slug, as the URL spells it.
    pub project: String,
    /// `nobody`, `queries` or `control`.
    pub ceiling: String,
    /// Whether whoever asks proved who they are in the last five minutes,
    /// or with this form. Only letting agents further in needs it.
    pub proven: bool,
}
