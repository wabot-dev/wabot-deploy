use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::organisations_listed_response::{
    OrganisationListed, OrganisationsListedResponse,
};
use crate::infra::repositories::tenants;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
) -> Result<OrganisationsListedResponse, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Queries).await?;
    let organisations = tenants::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|tenant| OrganisationListed {
            organisation: tenant.slug,
            name: tenant.name,
            domain: tenant.domain,
            memory_bytes: tenant.quota_memory,
            cpu_millicores: tenant.quota_cpu,
            disk_bytes: tenant.quota_disk,
        })
        .collect();
    Ok(OrganisationsListedResponse { organisations })
}
