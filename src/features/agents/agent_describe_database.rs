use std::path::Path;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::database::Engine;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Door;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::database_described_response::DatabaseDescribedResponse;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::infra::backup::Window;
use crate::infra::edge::policy;
use crate::infra::repositories::{allowlists, databases, ports};

pub fn moment(at_ms: i64) -> String {
    match time::OffsetDateTime::from_unix_timestamp(at_ms / 1000) {
        Ok(at) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            at.year(),
            u8::from(at.month()),
            at.day(),
            at.hour(),
            at.minute()
        ),
        Err(_) => String::new(),
    }
}

pub async fn run(
    database: &SqliteDatabase,
    data_dir: &Path,
    agent: &Agent,
    asked: &ServiceNamedRequest,
) -> Result<DatabaseDescribedResponse, String> {
    let (project, service) =
        agent_finds_a_service::run(database, agent, asked, AgentLevel::Queries).await?;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let Some(row) = databases::of_service(database, &service.id)
        .await
        .map_err(said)?
    else {
        return Err(format!(
            "\"{}\" is not a managed database. list_services says what each service is.",
            service.slug
        ));
    };
    let name = crate::infra::deploy::certificate_names(database, &project, &service)
        .await
        .into_iter()
        .next();
    let source = match &name {
        Some(name) => Some(policy::for_name(database, name).await),
        None => None,
    };
    let elsewhere = databases::primary_elsewhere(database, &service.id)
        .await
        .map_err(said)?;
    let container = format!("{}.{}", project.slug, service.slug);
    let sent = crate::infra::backup::plan::elsewhere(database, data_dir).await;
    let restorable = match (&elsewhere, row.mode.keeps_data()) {
        (_, false) => "It is a cache and keeps nothing, so no backup holds it.".to_string(),
        (Some(node), _) => format!(
            "Its primary runs on {}, which takes its backups: it is restored from that node's \
             console.",
            node.name
        ),
        (None, _)
            if sent.is_none()
                && !crate::infra::backup::kept_here(
                    data_dir,
                    &container,
                    &row.engine.backup_files(),
                ) =>
        {
            "No backup of it is kept yet.".to_string()
        }
        (None, _) => match crate::infra::backup::window_of(
            data_dir,
            &container,
            &service.id,
            row.engine == Engine::Postgres
                && crate::infra::node::settings::archiving(database).await,
        ) {
            Window::Between { from, to, gap } => format!(
                "To any moment between {} and {} UTC.{}",
                moment(from),
                moment(to),
                match gap {
                    true => " Its log has a hole after that, and nothing later is reached.",
                    false => "",
                }
            ),
            Window::OnlyTheBackup { at } => format!("To its backup of {} UTC.", moment(at)),
            Window::NoAnchor => "Its log is kept and no backup anchors it: nothing is \
                                 restored until a backup is taken."
                .to_string(),
            _ => "To its last backup, and no further.".to_string(),
        },
    };
    Ok(DatabaseDescribedResponse {
        engine: row.engine.as_str(),
        version: row.version,
        mode: row.mode.as_str(),
        published_port: ports::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .next()
            .and_then(|port| port.host_port),
        certificate: source
            .as_ref()
            .map_or("self_signed", |policy| policy.renew_with.as_str()),
        certificate_failing: source.and_then(|policy| policy.last_error),
        name,
        lets_in: allowlists::admitted(database, &Door::Service(service.id.clone()))
            .await
            .map_err(said)?
            .entries()
            .iter()
            .map(|entry| entry.address())
            .collect(),
        primary_slot: row.primary_slot,
        primary_on: elsewhere.map(|node| node.name),
        restorable,
        in_the_console: format!(
            "connect_service gives a service of the project a user of its own on it, which \
             nobody has to read. Its administrator's address, user and password are read by a \
             person at {}/projects/{}/services/{}, and who may connect to it is set at \
             {}/projects/{}/services/{}/settings/access.",
            agent.connection.issuer,
            project.slug,
            service.slug,
            agent.connection.issuer,
            project.slug,
            service.slug
        ),
        project: project.slug,
        service: service.slug,
    })
}
