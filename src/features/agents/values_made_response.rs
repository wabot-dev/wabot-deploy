/// Values the node made, for what writes them, and what may be said of
/// them: their names and their shape, and the public half of a key,
/// which is all that ever goes back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValuesMadeResponse {
    pub values: Vec<(String, String)>,
    pub say: String,
    pub public: String,
}
