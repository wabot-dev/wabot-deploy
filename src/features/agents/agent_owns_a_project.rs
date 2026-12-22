//! What only a project's owner does, through an agent of theirs.
//!
//! **There is no third level.** Control is what somebody who deploys
//! does; what is the owner's is done by an agent holding control whose
//! person is an owner, and by nobody else's. So a grant never has to say
//! "owner", and an owner who becomes a deployer takes it from their
//! agents at the next call, as everything else here.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::project::Project;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::roles::Access;
use crate::features::agents::agent_reaches_a_project;
use crate::infra::repositories::access;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    slug: &str,
) -> Result<(Project, Access), String> {
    let reach = agent_reaches_a_project::run(database, agent, slug, AgentLevel::Control).await?;
    let allowed = access::of(database, &agent.account, &reach.project.id)
        .await
        .map_err(|error| error.to_string())?;
    if !allowed.may_administer() {
        return Err(format!(
            "This is done by an owner of project \"{}\", and {} is not one: an agent is never \
             more than its person.",
            reach.project.slug, agent.account.username
        ));
    }
    Ok((reach.project, allowed))
}
