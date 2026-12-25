use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::agent::Agent;
use crate::domain::values::allowlist::{Allowlist, Door};
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::set_service_list_request::SetServiceListRequest;
use crate::features::services::set_service_allowlist_request::SetServiceAllowlistRequest;
use crate::features::services::{
    node_user_set_service_allowlist, tenant_user_set_service_allowlist,
};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{allowlist_sets, allowlists};

/// Who may connect to a service, a database or a store: its own list,
/// whole. **Asked first whenever it changes whom that is**, saying whom
/// it lets in now and whom it would: it applies at once, and a list is
/// how something is opened to the internet or closed to its clients.
/// Decided by Jorge on 2026-12-25; until then no tool wrote a list.
///
/// A note changed on the same addresses lets in nobody new, and is
/// written without asking.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetServiceListRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let wanted = Allowlist::of_entries(&asked.lets_in)?;
    let held = allowlists::of(database, &Door::Service(service.id.clone()))
        .await
        .map_err(|error| error.to_string())?;
    let shared: Vec<String> = allowlist_sets::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .map(|set| set.name)
        .collect();
    let beside = match shared.is_empty() {
        true => String::new(),
        false => format!(
            " The shared lists it takes ({}) keep letting in theirs.",
            shared.join(", ")
        ),
    };
    if held.networks() != wanted.networks() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Replace who may connect to \"{}\" in project \"{}\"? Its own list lets in {} now \
             and would let in {}.{beside} It applies at once, with no deployment: whoever is \
             outside is refused from then on.",
            service.slug,
            project.slug,
            held.in_words(),
            wanted.in_words()
        )));
    }
    let request = SetServiceAllowlistRequest { allowlist: wanted };
    match node_user::belongs_here(&agent.account) {
        true => {
            node_user_set_service_allowlist::run(
                database,
                deployer,
                &agent.account,
                &service,
                &request,
            )
            .await
        }
        false => {
            tenant_user_set_service_allowlist::run(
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
        "The own list of \"{}\" lets in {} now.{beside}",
        service.slug,
        request.allowlist.in_words()
    )))
}
