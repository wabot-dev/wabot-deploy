use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Door;
use crate::domain::values::capability::Capability;
use crate::features::agents::agent_reaches_a_project;
use crate::features::agents::project_described_response::{
    Group, Offered, ProjectDescribedResponse, SharedList,
};
use crate::features::agents::project_named_request::ProjectNamedRequest;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{
    allowlist_sets, allowlists, egress, env_groups, projects, services,
};

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    agent: &Agent,
    asked: &ProjectNamedRequest,
) -> Result<ProjectDescribedResponse, String> {
    let reach =
        agent_reaches_a_project::run(database, agent, &asked.project, AgentLevel::Queries).await?;
    let project = reach.project;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let held = services::all(database, Some(&project.id))
        .await
        .map_err(said)?;
    let named = |ids: Vec<String>| -> Vec<String> {
        held.iter()
            .filter(|service| ids.contains(&service.id))
            .map(|service| service.slug.clone())
            .collect()
    };

    let mut groups = Vec::new();
    for group in env_groups::of_project(database, &project.id)
        .await
        .map_err(said)?
    {
        groups.push(Group {
            taken_by: named(
                env_groups::services_using(database, &group.id)
                    .await
                    .map_err(said)?,
            ),
            name: group.name,
            variables: group.env.into_keys().collect(),
        });
    }
    let mut lists = Vec::new();
    for set in allowlist_sets::of_project(database, &project.id)
        .await
        .map_err(said)?
    {
        lists.push(SharedList {
            used_by: named(
                allowlist_sets::services_using(database, &set.id)
                    .await
                    .map_err(said)?,
            ),
            lets_in: set
                .list
                .entries()
                .iter()
                .map(|entry| entry.address())
                .collect(),
            entries: set.list.written(),
            name: set.name,
        });
    }

    let running = crate::infra::network::candidates_for(database, Capability::Host)
        .await
        .map_err(|error| error.to_string())?;
    let keeping = crate::infra::network::candidates_for(database, Capability::Store)
        .await
        .map_err(|error| error.to_string())?;
    let exits = deployer
        .exit_candidates()
        .await
        .map_err(|error| error.to_string())?;
    let chosen = egress::exits_of(database, &project.id)
        .await
        .map_err(said)?;
    let every = crate::infra::network::all(database)
        .await
        .map_err(|error| error.to_string())?;
    let nodes = every
        .iter()
        .map(|node| Offered {
            node: node.id.clone(),
            name: node.name.clone(),
            this_node: node.is_self,
            runs_services: running.iter().any(|runner| runner.id == node.id),
            keeps_data: keeping.iter().any(|keeper| keeper.id == node.id),
            may_be_an_exit: exits.iter().any(|exit| exit.node_id == node.id),
            is_an_exit: exits
                .iter()
                .any(|exit| exit.node_id == node.id && chosen.contains(&exit.address)),
            draining: node.draining_at.is_some(),
        })
        .filter(|offered| offered.runs_services || offered.keeps_data || offered.may_be_an_exit)
        .collect();

    let registry_list = allowlists::of(database, &Door::ProjectRegistry(project.id.clone()))
        .await
        .map_err(said)?;

    Ok(ProjectDescribedResponse {
        registry: projects::registry_domain(database, &project.id)
            .await
            .map_err(said)?,
        registry_lets_in: registry_list
            .entries()
            .iter()
            .map(|entry| entry.address())
            .collect(),
        registry_entries: registry_list.written(),
        groups,
        lists,
        may_connect_to: egress::of_project(database, &project.id)
            .await
            .map_err(said)?
            .text()
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .map(str::to_string)
            .collect(),
        leaves_through: chosen.iter().map(|address| address.to_string()).collect(),
        nodes,
        in_the_console: format!(
            "Who is in the project, its push tokens, the destinations it may connect to, and \
             what agents may hold on it are set by a person, at {}/projects/{}/settings.",
            agent.connection.issuer, project.slug
        ),
        project: project.slug,
        name: project.name,
    })
}
