use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::agent::Agent;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::allowlist::Door;
use crate::features::agents::agent_finds_a_service;
use crate::features::agents::service_described_response::{
    Copy, Happened, Kept, Opened, Redirected, Released, Revised, ServiceDescribedResponse, Variable,
};
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::infra::clock::now_ms;
use crate::infra::repositories::{
    allowlist_sets, allowlists, config_history, edges, env_groups, ports, redirects, releases,
    replicas, service_events, volumes,
};

const RELEASES: usize = 5;
const REVISIONS: usize = 5;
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
    let mut groups = Vec::new();
    for group in env_groups::of_service(database, &service.id)
        .await
        .map_err(said)?
    {
        variables.extend(group.env.keys().map(|name| Variable {
            name: name.clone(),
            from: group.name.clone(),
        }));
        groups.push(group.name);
    }
    let chosen = edges::of_service(database, &service.id)
        .await
        .map_err(said)?;
    let mut opened = Vec::new();
    for port in ports::of_service(database, &service.id)
        .await
        .map_err(said)?
    {
        let mut answered_by = Vec::new();
        for (_, node) in chosen
            .iter()
            .filter(|(hostname, _)| port.hostname.as_deref() == Some(hostname.as_str()))
        {
            answered_by.push(
                crate::infra::network::find(database, node)
                    .await
                    .map_err(|error| error.to_string())?
                    .map_or_else(|| node.clone(), |row| row.name),
            );
        }
        opened.push(Opened {
            port: port.id,
            container_port: port.container_port,
            hostname: port.hostname,
            published_port: port.host_port,
            answered_by,
        });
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
        disk_bytes: service.disk_limit,
        track_tag: service.track_tag.clone(),
        auto_deploy: service.auto_deploy,
        log_budget_bytes: service.log_budget,
        log_timestamps: service.log_timestamps,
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
        ports: opened,
        redirects: redirects::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .map(|redirect| Redirected {
                hostname: redirect.hostname,
                to: redirect.target,
            })
            .collect(),
        volumes: volumes::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .map(|volume| Kept {
                volume: volume.id,
                name: volume.name,
                path: volume.path,
            })
            .collect(),
        lets_in: allowlists::admitted(database, &Door::Service(service.id.clone()))
            .await
            .map_err(said)?
            .entries()
            .iter()
            .map(|entry| entry.address())
            .collect(),
        own_list: allowlists::of(database, &Door::Service(service.id.clone()))
            .await
            .map_err(said)?
            .written(),
        shared_lists: allowlist_sets::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .map(|set| set.name)
            .collect(),
        groups,
        variables,
        revisions: config_history::of_service(database, &service.id)
            .await
            .map_err(said)?
            .into_iter()
            .take(REVISIONS)
            .map(|revision| Revised {
                revision: revision.id,
                seconds_ago: (now - revision.created_at) / 1000,
                reason: revision.reason,
                names: revision.env.into_keys().collect(),
            })
            .collect(),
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
