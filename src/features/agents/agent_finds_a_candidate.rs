//! A node an agent named for something a node has to have agreed to: to
//! run a copy, to keep data, to answer for a name.

use wabot::sqlite::SqliteDatabase;

use crate::domain::values::capability::Capability;
use crate::infra::network::Node;

/// By name or by id, among the nodes that agreed, this one included. The
/// refusal lists them, so that a name typed wrong is answered with the
/// ones that would do; `describe_project` is where they are read.
pub async fn run(
    database: &SqliteDatabase,
    capability: Capability,
    named: &str,
) -> Result<Node, String> {
    let named = named.trim();
    let candidates = crate::infra::network::candidates_for(database, capability)
        .await
        .map_err(|error| error.to_string())?;
    let offered: Vec<String> = candidates.iter().map(|node| node.name.clone()).collect();
    candidates
        .into_iter()
        .find(|node| node.id == named || node.name == named)
        .ok_or_else(|| match offered.is_empty() {
            true => format!("No node has agreed to do that for this one, \"{named}\" included."),
            false => format!(
                "\"{named}\" is not a node that has agreed to do that for this one. The ones \
                 that have: {}.",
                offered.join(", ")
            ),
        })
}
