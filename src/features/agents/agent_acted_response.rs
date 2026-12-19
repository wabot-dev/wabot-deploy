/// What a use case that cannot be taken back answers.
///
/// **It asks before it acts, and the asking is its own.** It has already
/// found the thing and checked that the agent may change it, so the
/// question it hands back names what would really be destroyed, and a
/// call that would have been refused never puts a question in front of
/// anybody.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentActedResponse<T> {
    /// Put this to the person, and call again saying what they answered.
    Ask(String),
    Done(T),
}
