use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::domain::values::capability::Capability;
use crate::features::services::create_service_request::CreateServiceRequest as Asked;
use crate::features::services::service_created_response::ServiceCreatedResponse;
use crate::infra::deploy::Deployer;
use crate::infra::network;
use crate::infra::repositories::access;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    asked: &Asked,
    env: &[(String, String)],
) -> Result<ServiceCreatedResponse, String> {
    if !node_user::belongs_here(account) {
        return Err("that is not this console's to make".into());
    }

    let Some((project, allowed)) = access::find_project(database, account, &asked.project)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("no such project".into());
    };
    if !allowed.may_deploy() {
        return Err("you may look at this project, not change it".into());
    }

    let first_on = match asked.on.trim() {
        "" => None,
        id => match network::candidates_for(database, Capability::Host)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|node| node.id == id)
        {
            Some(node) if node.is_self => None,
            Some(node) => Some(node),
            None => return Err("that node has not agreed to run containers for this one".into()),
        },
    };

    crate::domain::entities::service::Service::new(&project.id, &asked.name, &asked.image, env)
        .map_err(|error| error.to_string())?;
    deployer
        .room_to_make(&project, first_on.as_ref(), asked.ceilings, None)
        .await?;

    let service = crate::infra::repositories::services::create_on(
        database,
        &project.id,
        &asked.name,
        &asked.image,
        env,
        first_on.as_ref().map(|node| node.id.as_str()),
        asked.ceilings,
    )
    .await
    .map_err(|error| error.to_string())?;
    crate::infra::repositories::allowlists::set(
        database,
        &crate::domain::values::allowlist::Door::Service(service.id.clone()),
        &asked.allowlist,
    )
    .await
    .map_err(|error| error.to_string())?;

    Ok(ServiceCreatedResponse {
        service_id: service.id,
        project_slug: project.slug,
        service_slug: service.slug,
    })
}

#[cfg(test)]
mod tests {
    use crate::features::services::create_service_request::CreateServiceRequest;
    use crate::infra::repositories::{projects, services};

    /// The node's own projects answer to no quota, and to the room on the
    /// node the first copy goes on like anybody's.
    #[tokio::test]
    async fn a_service_of_the_nodes_own_that_does_not_fit_where_it_would_run_is_not_made() {
        const MB: u64 = 1024 * 1024;
        let organisation = crate::features::fixtures::organisation().await;
        let database = &organisation.database;
        let project = projects::create(database, "Ours").await.expect("project");
        crate::infra::network::save(
            database,
            &crate::infra::network::Node {
                update_note: None,
                version: None,
                wanted_version: None,
                usage: None,
                draining_at: None,
                capacity: Some(crate::infra::network::Capacity {
                    memory_allocatable: 512 * MB,
                    memory_committed: 384 * MB,
                    cpu_allocatable: 1_000,
                    cpu_committed: 0,
                    unbounded: 0,
                }),
                id: "nd-full".into(),
                name: "nd-full.example".into(),
                kind: crate::infra::network::Kind::Private,
                endpoint: None,
                public_key: Some("k".into()),
                overlay_ip: Some("10.42.0.7".into()),
                is_self: false,
                last_seen_at: None,
                allows: vec![crate::domain::values::capability::Capability::Host],
                ca_pem: None,
            },
        )
        .await
        .expect("node");
        let deployer = crate::infra::deploy::Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        let asked = |name: &str, memory: u64| CreateServiceRequest {
            project: project.slug.clone(),
            name: name.into(),
            image: String::new(),
            env: String::new(),
            on: "nd-full".into(),
            ceilings: crate::domain::entities::service::Ceilings {
                memory,
                cpu_millicores: 500,
            },
            allowlist: Default::default(),
        };

        let refused = super::run(
            database,
            &deployer,
            &organisation.operator,
            &asked("big", 256 * MB),
            &[],
        )
        .await
        .expect_err("128 MB left and 256 MB asked");
        assert!(
            refused.starts_with("nd-full.example has 512 MB to promise"),
            "{refused}"
        );
        assert!(services::in_project(database, &project.id, "big")
            .await
            .expect("query")
            .is_none());

        super::run(
            database,
            &deployer,
            &organisation.operator,
            &asked("small", 128 * MB),
            &[],
        )
        .await
        .expect("what fits is made");
    }
}
