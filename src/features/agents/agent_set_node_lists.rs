use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Allowlist;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::set_node_lists_request::SetNodeListsRequest;
use crate::features::node::node_user_set_node_allowlists;
use crate::features::node::set_node_allowlists_request::SetNodeAllowlistsRequest;
use crate::infra::deploy::Deployer;

fn list(entries: &[String], door: &str) -> Result<Allowlist, String> {
    Allowlist::parse(&entries.join("\n")).map_err(|reason| format!("{door}: {reason}"))
}

fn shown(entries: &[String]) -> String {
    match entries.is_empty() {
        true => "nobody".to_string(),
        false => entries.join(", "),
    }
}

/// Always asked, and **the list has to keep letting in the address this
/// agent calls from**, as the form asks of the person saving it: the
/// console is the way back from every other mistake here, and an agent
/// that shut itself out could not undo it.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetNodeListsRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let request = SetNodeAllowlistsRequest {
        console: list(&asked.console, "console")?,
        registry: list(&asked.registry, "registry")?,
        ssh: list(&asked.ssh, "ssh")?,
        client: agent
            .connection
            .last_address
            .as_deref()
            .and_then(|address| address.parse().ok()),
    };
    if let Some(client) = request.client {
        if !request.console.admits(client) && !crate::infra::edge::routes::is_this_machine(client) {
            return Err(format!(
                "That console list does not let in {client}, the address you call from: saving \
                 it would shut this agent out with no way to undo it. Add it, or a range that \
                 holds it."
            ));
        }
    }
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Replace who may reach this node? Console: {}. Registry: {}. SSH: {}. It applies \
             at once, and whoever is outside the new lists is shut out. The way back from a \
             list that shut everybody out is `wabot-deploy allowlist`, on the machine itself.",
            shown(&asked.console),
            shown(&asked.registry),
            shown(&asked.ssh)
        )));
    }
    node_user_set_node_allowlists::run(database, deployer, &agent.account, &request).await?;
    Ok(AgentActedResponse::Done(format!(
        "Who may reach this node now: console {}; registry {}; SSH {}.",
        shown(&asked.console),
        shown(&asked.registry),
        shown(&asked.ssh)
    )))
}
