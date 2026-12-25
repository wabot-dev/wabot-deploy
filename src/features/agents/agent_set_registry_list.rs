use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::allowlist::{Allowlist, Door};
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_owns_a_project;
use crate::features::agents::set_registry_list_request::SetRegistryListRequest;
use crate::features::projects::set_registry_allowlist_request::SetRegistryAllowlistRequest;
use crate::features::projects::{
    node_user_set_registry_allowlist, tenant_user_set_registry_allowlist,
};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{allowlists, projects};

const NAMELESS: &str = "It has no name of its own, so this guards nothing yet: its images are \
                        pushed under the node's name, which the node's list guards. \
                        set_registry_domain gives it one.";

/// An owner's, as in the console. **Asked first when it changes whom it
/// lets in.** The list guards the name the project's registry was given:
/// a project pushed to under the node's own name is guarded by the
/// node's list, and the answer says so.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetRegistryListRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, allowed) = agent_owns_a_project::run(database, agent, &asked.project).await?;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let wanted = Allowlist::of_entries(&asked.lets_in)?;
    let held = allowlists::of(database, &Door::ProjectRegistry(project.id.clone()))
        .await
        .map_err(said)?;
    let name = projects::registry_domain(database, &project.id)
        .await
        .map_err(said)?;
    if held.networks() != wanted.networks() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Replace who may reach the registry of project \"{}\"{}? It lets in {} now and \
             would let in {}. {}",
            project.slug,
            match &name {
                Some(name) => format!(", at {name}"),
                None => String::new(),
            },
            held.in_words(),
            wanted.in_words(),
            match &name {
                Some(_) =>
                    "It applies at once: a push or a pull from outside it is refused. Nodes of \
                     this network are let in whatever it says.",
                None => NAMELESS,
            }
        )));
    }
    let request = SetRegistryAllowlistRequest { allowlist: wanted };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_set_registry_allowlist::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
        false => {
            tenant_user_set_registry_allowlist::run(
                database,
                deployer,
                &agent.account,
                &project,
                &allowed,
                &request,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(format!(
        "The registry of project \"{}\" lets in {} now.{}",
        project.slug,
        request.allowlist.in_words(),
        match name {
            Some(_) => String::new(),
            None => format!(" {NAMELESS}"),
        }
    )))
}
