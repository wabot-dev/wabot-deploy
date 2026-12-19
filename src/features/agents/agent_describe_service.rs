use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::service_described_response::{
    Copy, Happened, Opened, Released, ServiceDescribedResponse, Variable,
};
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::infra::clock::now_ms;
use crate::infra::repositories::{
    env_groups, ports, redirects, releases, replicas, service_events,
};

const RELEASES: usize = 5;
const EVENTS: usize = 15;

pub async fn run(
    database: &SqliteDatabase,
    agent: &Agent,
    asked: &ServiceNamedRequest,
) -> Result<ServiceDescribedResponse, String> {
    let (project, service) =
        agent_finds_a_service::run(database, agent, asked, AgentLevel::Queries).await?;
    let said = |error: crate::domain::errors::PlatformError| error.to_string();
    let now = now_ms();

    let mut variables: Vec<Variable> = service
        .env
        .keys()
        .map(|name| Variable {
            name: name.clone(),
            from: "service".into(),
        })
        .collect();
    for group in env_groups::of_service(database, &service.id)
        .await
        .map_err(said)?
    {
        variables.extend(group.env.keys().map(|name| Variable {
            name: name.clone(),
            from: group.name.clone(),
        }));
    }

    Ok(ServiceDescribedResponse {
        note: crate::features::agents::agent_list_services::PRINTED,
        project: project.slug,
        service: service.slug.clone(),
        name: service.name.clone(),
        kind: service.kind.as_str(),
        image: service.image.clone(),
        wanted: service.desired_state.as_str(),
        failing: service.last_error.clone(),
        entrypoint: service.entrypoint.as_ref().map(ToString::to_string),
        command: service.command.as_ref().map(ToString::to_string),
        memory_bytes: service.memory_limit,
        cpu_millicores: service.cpu_millicores,
        auto_deploy: service.auto_deploy,
        copies: replicas::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .filter(|copy| copy.evicted_at.is_none())
            .map(|copy| Copy {
                slot: copy.slot,
                node: copy.node_id,
                address: copy.address,
                failing: copy.last_error,
            })
            .collect(),
        ports: ports::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .map(|port| Opened {
                container_port: port.container_port,
                hostname: port.hostname,
                published_port: port.host_port,
            })
            .collect(),
        redirects: redirects::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .map(|redirect| redirect.hostname)
            .collect(),
        variables,
        releases: releases::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .take(RELEASES)
            .map(|release| Released {
                release: release.id,
                reference: release.reference,
                source: release.source.as_str(),
                seconds_ago: (now - release.created_at) / 1000,
                deployed: release.deployed_at.is_some(),
            })
            .collect(),
        events: service_events::of_service(database, &service.id, now)
            .await
            .map_err(said)?
            .into_iter()
            .rev()
            .take(EVENTS)
            .map(|event| Happened {
                what: event.kind.as_str(),
                seconds_ago: (now - event.at) / 1000,
                exit_code: event.code,
                detail: event.detail,
            })
            .collect(),
    })
}
