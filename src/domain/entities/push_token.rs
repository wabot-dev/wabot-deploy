//! A push token: what a `docker login` presents.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PushToken {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub created_at: i64,
    /// When something last authenticated with it — the answer to "is
    /// this one still in use" before somebody revokes it.
    pub last_used_at: Option<i64>,
}

const FOR_A_NODE: &str = "errand to ";

impl PushToken {
    /// What the token a node pulls this project's images with is called.
    pub fn name_for_node(node_id: &str) -> String {
        format!("{FOR_A_NODE}{node_id}")
    }

    /// The node it was made for, or nothing when a person made it.
    pub fn node(&self) -> Option<&str> {
        self.name.strip_prefix(FOR_A_NODE)
    }
}
