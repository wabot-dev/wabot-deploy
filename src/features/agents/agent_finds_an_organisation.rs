//! The organisation an agent named, on a node it holds enough of.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::tenant::Tenant;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::infra::repositories::tenants;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    organisation: &str,
    needed: AgentLevel,
) -> Result<Tenant, String> {
    agent_reaches_the_node::run(database, agent, needed).await?;
    tenants::find(database, organisation.trim())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| {
            format!(
                "This node has no organisation \"{organisation}\". list_organisations gives \
                 the ones it has."
            )
        })
}
