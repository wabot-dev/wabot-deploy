use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::allowlist::{Allowlist, Door};
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::take_shared_lists_request::TakeSharedListsRequest;
use crate::features::services::set_service_allowlist_sets_request::SetServiceAllowlistSetsRequest;
use crate::features::services::{
    node_user_set_service_allowlist_sets, tenant_user_set_service_allowlist_sets,
};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{allowlist_sets, allowlists};

/// The shared lists a service takes beside its own, by name, because a
/// list's id is on no answer an agent reads. **Asked first when it
/// changes which**, with whom the service would let in once they are
/// added to its own.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &TakeSharedListsRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let held = allowlist_sets::of_project(database, &project.id)
        .await
        .map_err(said)?;
    let mut taken = Vec::with_capacity(asked.lists.len());
    for named in &asked.lists {
        let Some(set) = held.iter().find(|set| set.name == named.trim()) else {
            return Err(format!(
                "Project \"{}\" has no shared list \"{named}\". The ones it has: {}.",
                project.slug,
                match held.is_empty() {
                    true => "none".to_string(),
                    false => held
                        .iter()
                        .map(|set| set.name.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                }
            ));
        };
        if !taken
            .iter()
            .any(|kept: &&crate::domain::entities::allowlist_set::AllowlistSet| kept.id == set.id)
        {
            taken.push(set);
        }
    }
    let names = |sets: &[String]| match sets.is_empty() {
        true => "no shared list".to_string(),
        false => sets.join(", "),
    };
    let mut before: Vec<String> = allowlist_sets::of_service(database, &service.id)
        .await
        .map_err(said)?
        .into_iter()
        .map(|set| set.name)
        .collect();
    let mut after: Vec<String> = taken.iter().map(|set| set.name.clone()).collect();
    before.sort();
    after.sort();
    let own = allowlists::of(database, &Door::Service(service.id.clone()))
        .await
        .map_err(said)?;
    let mut entries = own.entries().to_vec();
    for set in &taken {
        entries.extend(set.list.entries().iter().cloned());
    }
    let would = Allowlist::new(entries).in_words();
    if before != after && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Have \"{}\" in project \"{}\" take {} instead of {}? With its own list it would \
             let in {would}. It applies at once, with no deployment.",
            service.slug,
            project.slug,
            names(&after),
            names(&before)
        )));
    }
    let request = SetServiceAllowlistSetsRequest {
        set_ids: taken.iter().map(|set| set.id.clone()).collect(),
    };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_set_service_allowlist_sets::run(
                database,
                deployer,
                &agent.account,
                &service,
                &request,
            )
            .await
        }
        false => {
            tenant_user_set_service_allowlist_sets::run(
                database,
                deployer,
                &agent.account,
                &service,
                &request,
            )
            .await
        }
    }?;
    Ok(AgentActedResponse::Done(format!(
        "\"{}\" takes {} now, and with its own list lets in {would}.",
        service.slug,
        names(&after)
    )))
}
