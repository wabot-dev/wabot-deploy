use wabot::prelude::Container;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_reaches_the_node;
use crate::features::agents::declare_name_servers_request::DeclareNameServersRequest;
use crate::features::dns::node_user_set_name_servers;
use crate::features::dns::set_name_servers_request::SetNameServersRequest;

/// **Asked first when it takes a name away.** A registrar that lists a
/// name this node stops answering as sends resolvers to nobody, for every
/// zone that listed it, whichever project it is in.
pub async fn run(
    database: &SqliteDatabase,
    container: &Container,
    agent: &Agent,
    asked: &DeclareNameServersRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    agent_reaches_the_node::run(database, agent, AgentLevel::Control).await?;
    let names: Vec<String> = asked
        .names
        .iter()
        .map(|name| name.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|name| !name.is_empty())
        .collect();
    let taken: Vec<String> = crate::infra::dns::names::declared(database)
        .await
        .into_iter()
        .filter(|declared| !names.contains(&declared.to_ascii_lowercase()))
        .collect();
    if !taken.is_empty() && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Stop this node answering DNS as: {}? A registrar that still lists one of those \
             sends resolvers to a name nothing answers as, for every zone that gave it, \
             whichever project it is in.",
            taken.join(", ")
        )));
    }
    let request = SetNameServersRequest {
        names: names.clone(),
    };
    node_user_set_name_servers::run(database, container, &agent.account, &request).await?;
    Ok(AgentActedResponse::Done(match names.is_empty() {
        true => "This node answers DNS as its own domain.".to_string(),
        false => format!(
            "This node answers DNS as: {}. describe_node_dns shows whether each leads back to \
             it.",
            names.join(", ")
        ),
    }))
}
