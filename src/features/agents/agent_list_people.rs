use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::people_listed_response::{PeopleListedResponse, PersonListed};
use crate::infra::repositories::tenants;

/// Who somebody is and what they may do is read here and changed in the
/// console: inviting, a role, a sign-in link are each a way in.
pub const IN_THE_CONSOLE: &str = "Inviting somebody, changing a role, removing them and signing \
     them out are done by a person in the console, under People: each is a way in or out.";

pub async fn run(database: &SqliteDatabase, agent: &Agent) -> Result<PeopleListedResponse, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Queries).await?;
    let organisations = tenants::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let people = crate::infra::accounts::all(database)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|account| PersonListed {
            role: account.role.as_str(),
            organisation: account.tenant_id.as_ref().map(|id| {
                organisations
                    .iter()
                    .find(|tenant| tenant.id == *id)
                    .map(|tenant| tenant.slug.clone())
                    .unwrap_or_else(|| id.clone())
            }),
            username: account.username,
        })
        .collect();
    Ok(PeopleListedResponse {
        people,
        note: IN_THE_CONSOLE,
    })
}
