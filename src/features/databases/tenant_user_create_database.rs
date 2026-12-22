use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::tenant_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::databases::create_database_request::CreateDatabaseRequest;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::access;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    asked: &CreateDatabaseRequest,
) -> Result<(Project, Service), String> {
    if !tenant_user::belongs_here(account) {
        return Err("that is not this console's to make".into());
    }

    let Some((project, allowed)) = access::find_project(database, account, &asked.project)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("no such project".into());
    };
    if !allowed.may_deploy() {
        return Err("you cannot deploy in this project".into());
    }

    // Blank is not "no ceiling" here. An unbounded database on a node
    // with one core is the node, so the form's empty answer is the
    // form's default answer.
    let memory_limit = crate::domain::policies::presets::parse(&asked.memory)?
        .unwrap_or(crate::features::databases::create_database_command::DEFAULT_PRESET);

    let on = match asked.on.trim() {
        "" => None,
        id => match crate::infra::network::candidates_for(
            database,
            crate::domain::values::capability::Capability::Store,
        )
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|node| node.id == id)
        {
            Some(node) if node.is_self => None,
            Some(node) => Some(node),
            None => return Err("that node has not agreed to keep data for this one".into()),
        },
    };
    deployer
        .room_to_make(
            &project,
            on.as_ref(),
            crate::domain::entities::service::Ceilings {
                memory: memory_limit,
                ..Default::default()
            },
            None,
        )
        .await?;

    let (service, _) = crate::features::databases::create_database_command::CreateDatabase {
        project_id: &project.id,
        name: &asked.name,
        engine: crate::domain::entities::database::Engine::parse(&asked.engine),
        version: &asked.version,
        memory_limit,
        image: asked.image.as_deref(),
        on: on.as_ref().map(|node| node.id.as_str()),
        mode: crate::domain::entities::database::Mode::parse(&asked.mode),
    }
    .run(database)
    .await
    .map_err(|error| error.to_string())?;
    crate::infra::repositories::allowlists::set(
        database,
        &crate::domain::values::allowlist::Door::Service(service.id.clone()),
        &asked.allowlist,
    )
    .await
    .map_err(|error| error.to_string())?;

    Ok((project, service))
}

#[cfg(test)]
mod tests {
    use crate::features::databases::create_database_request::CreateDatabaseRequest;
    use crate::infra::repositories::{projects, services, tenants};

    const MB: u64 = 1024 * 1024;

    fn deployer(database: &wabot::sqlite::SqliteDatabase) -> crate::infra::deploy::Deployer {
        crate::infra::deploy::Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        )
    }

    #[tokio::test]
    async fn an_organisation_makes_a_database_from_an_image_of_its_own() {
        let organisation = crate::features::fixtures::organisation().await;
        let project = projects::create_for(
            &organisation.database,
            "Acme site",
            organisation.admin.tenant_id.as_deref(),
        )
        .await
        .expect("acme's project");
        let asked = |image: &str| CreateDatabaseRequest {
            project: project.slug.clone(),
            name: "vectors".into(),
            engine: "postgres".into(),
            version: "17".into(),
            memory: String::new(),
            mode: String::new(),
            image: Some(image.into()),
            on: String::new(),
            allowlist: Default::default(),
        };

        let deployer = deployer(&organisation.database);

        let refused = super::run(
            &organisation.database,
            &deployer,
            &organisation.admin,
            &asked("pgvector/pgvector:pg17-trixie"),
        )
        .await
        .expect_err("a reference with no registry");
        assert!(
            refused.contains("docker.io/pgvector/pgvector:pg17-trixie"),
            "{refused}"
        );

        let (_, service) = super::run(
            &organisation.database,
            &deployer,
            &organisation.admin,
            &asked("docker.io/pgvector/pgvector:pg17-trixie"),
        )
        .await
        .expect("made");
        assert_eq!(service.image, "docker.io/pgvector/pgvector:pg17-trixie");
    }

    fn orders(project: &str, memory: u64, on: &str) -> CreateDatabaseRequest {
        CreateDatabaseRequest {
            project: project.into(),
            name: "orders".into(),
            engine: "postgres".into(),
            version: "17".into(),
            memory: memory.to_string(),
            mode: String::new(),
            image: None,
            on: on.into(),
            allowlist: Default::default(),
        }
    }

    /// Only the form for a plain service asked its organisation's quota: a
    /// database was made past a spent one, and started.
    #[tokio::test]
    async fn a_database_over_its_organisations_quota_is_not_made() {
        let organisation = crate::features::fixtures::organisation().await;
        let database = &organisation.database;
        let tenant = organisation.admin.tenant_id.clone().expect("a tenant");
        let project = projects::create_for(database, "Acme site", Some(&tenant))
            .await
            .expect("acme's project");
        tenants::set_quota(database, &tenant, Some(256 * MB), None, None)
            .await
            .expect("quota");
        let deployer = deployer(database);

        let refused = super::run(
            database,
            &deployer,
            &organisation.admin,
            &orders(&project.slug, 512 * MB, ""),
        )
        .await
        .expect_err("512 MB asked of 256");
        assert!(refused.contains("256 MB"), "{refused}");
        assert!(
            services::in_project(database, &project.id, "orders")
                .await
                .expect("query")
                .is_none(),
            "a refusal left a database behind"
        );

        super::run(
            database,
            &deployer,
            &organisation.admin,
            &orders(&project.slug, 256 * MB, ""),
        )
        .await
        .expect("what fits is made");
    }

    /// Nor was the node its primary goes on asked whether it had the room.
    #[tokio::test]
    async fn a_database_that_does_not_fit_where_it_would_run_is_not_made() {
        let organisation = crate::features::fixtures::organisation().await;
        let database = &organisation.database;
        let project = projects::create_for(
            database,
            "Acme site",
            organisation.admin.tenant_id.as_deref(),
        )
        .await
        .expect("acme's project");
        crate::infra::network::save(
            database,
            &crate::infra::network::Node {
                update_note: None,
                version: Some(env!("CARGO_PKG_VERSION").into()),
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
                allows: vec![crate::domain::values::capability::Capability::Store],
                ca_pem: None,
            },
        )
        .await
        .expect("node");
        let deployer = deployer(database);

        let refused = super::run(
            database,
            &deployer,
            &organisation.admin,
            &orders(&project.slug, 256 * MB, "nd-full"),
        )
        .await
        .expect_err("128 MB left and 256 MB asked");
        assert!(refused.contains("nd-full.example"), "{refused}");
        assert!(
            services::in_project(database, &project.id, "orders")
                .await
                .expect("query")
                .is_none(),
            "a refusal left a database behind"
        );

        super::run(
            database,
            &deployer,
            &organisation.admin,
            &orders(&project.slug, 128 * MB, "nd-full"),
        )
        .await
        .expect("what fits is made");
    }
}
