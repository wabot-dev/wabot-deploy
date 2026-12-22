//! The managed database an agent named, in a project it holds control
//! on, and administered from this node.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::agents::agent_finds_a_service;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    project: &str,
    service: &str,
) -> Result<(Project, Service), String> {
    let (project, service) =
        agent_finds_a_service::to_change(database, agent, project, service).await?;
    if !service.kind.is_database() {
        return Err(format!(
            "\"{}\" is not a managed database. list_services says what each service is.",
            service.slug
        ));
    }
    Ok((project, service))
}
