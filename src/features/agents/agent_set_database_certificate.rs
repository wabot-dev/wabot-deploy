use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::agent_finds_a_database;
use crate::features::agents::sign_database_request::SignDatabaseRequest;
use crate::features::databases::check_database_certificate_command::CheckDatabaseCertificate;
use crate::infra::edge::policy::{self, RenewWith};

/// Signed here or ordered from a public authority; a certificate read
/// from files is the machine's, and stays in the console. **Changing who
/// signs it asks first**: a client that trusts only the one it is shown
/// now refuses the next.
pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &SignDatabaseRequest,
    confirmed: bool,
) -> Result<AgentActedResponse<String>, String> {
    let (project, service) =
        agent_finds_a_database::run(database, agent, &asked.project, &asked.service).await?;
    let wanted = match asked.signed_here {
        true => RenewWith::SelfSigned,
        false => RenewWith::Acme,
    };
    let name = CheckDatabaseCertificate {
        project: &project,
        service: &service,
        renew_with: &wanted,
    }
    .run(database)
    .await?;
    let held = policy::for_name(database, &name).await.renew_with;
    let signer = |source: &RenewWith| match source {
        RenewWith::Acme => "ordered from a public authority",
        RenewWith::SelfSigned => "signed by this node",
        RenewWith::File { .. } => "read from files on the node",
    };
    if held == wanted {
        return Ok(AgentActedResponse::Done(format!(
            "The certificate of {name} is {} already.",
            signer(&held)
        )));
    }
    if !confirmed {
        return Ok(AgentActedResponse::Ask(format!(
            "Have {name}, the database \"{}\" of project \"{}\", present a certificate {} \
             instead of one {}? A client that trusts only the one it is shown now will refuse \
             the next.",
            service.slug,
            project.slug,
            signer(&wanted),
            signer(&held)
        )));
    }
    policy::store_source(database, &name, &wanted).await?;
    Ok(AgentActedResponse::Done(format!(
        "The certificate of {name} is {} from now on; the next one is being issued.",
        signer(&wanted)
    )))
}
