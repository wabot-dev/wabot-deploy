use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::set_copies_request::SetCopiesRequest;
use crate::features::agents::{agent_finds_a_candidate, agent_finds_a_service};
use crate::features::services::set_service_placement_command::{On, SetServicePlacement};
use crate::infra::deploy::Deployer;
use crate::infra::repositories::replicas;

/// How many copies, and where the ones it adds go. **Fewer asks first**:
/// the copies over the count are stopped, the highest slots first, and
/// what one kept in a volume stays where it ran, which the question says.
/// Moving one that exists is `move_copy`.
pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &SetCopiesRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, &asked.project, &asked.service).await?;
    let held = replicas::of_service(database, &service.id)
        .await
        .map_err(|error| error.to_string())?
        .len() as u32;
    let typed = asked.on.as_deref().unwrap_or_default().trim();
    let (on, placed) = match typed {
        "" => (String::new(), "this node".to_string()),
        "anywhere" => ("anywhere".to_string(), "wherever there is room".to_string()),
        named => {
            let node =
                agent_finds_a_candidate::run(database, service.kind.placement_capability(), named)
                    .await?;
            match node.is_self {
                true => (String::new(), "this node".to_string()),
                false => (node.id, node.name),
            }
        }
    };
    if asked.copies < held && !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Run \"{}\" of project \"{}\" as {} instead of {}? Accepting stops the copies over \
             that, the highest slots first.{}",
            service.slug,
            project.slug,
            copies(asked.copies),
            copies(held),
            match deployer.keeps_volumes(&service).await {
                true =>
                    " What a copy kept in its volumes is not deleted with it: it stays on the \
                     node it ran on.",
                false => "",
            }
        )));
    }
    SetServicePlacement {
        project: &project,
        service: &service,
        slots: &[],
        replicas: &asked.copies.to_string(),
        on: &on,
    }
    .run(On { database, deployer })
    .await?;
    Ok(AgentActedResponse::Done(match asked.copies > held {
        true => format!(
            "\"{}\" runs as {} now: the ones added go on {placed}. describe_service says \
             where each is and how it started.",
            service.slug,
            copies(asked.copies)
        ),
        false => format!("\"{}\" runs as {} now.", service.slug, copies(asked.copies)),
    }))
}

fn copies(count: u32) -> String {
    match count {
        1 => "1 copy".to_string(),
        many => format!("{many} copies"),
    }
}
