//! Make a store of buckets: the service, its ceilings, its volume, its row
//! and its name — the name last, because it is the one step that asks DNS,
//! and a refusal there takes the rest back.

use sha2::Digest;
use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::object_store::ObjectStore;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::{Kind, Service};
use crate::domain::policies::{garage, presets};
use crate::features::buckets::create_store_request::CreateStoreRequest;
use crate::features::services::add_service_port_command::AddServicePort;
use crate::features::services::add_service_port_request::AddServicePortRequest;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{object_stores, services, volumes};

pub const DEFAULT_PRESET: u64 = 256 * 1024 * 1024;

pub struct CreateStore<'a> {
    pub project: &'a Project,
    pub asked: &'a CreateStoreRequest,
}

struct Sized {
    hostname: String,
    memory_limit: u64,
    disk_limit: u64,
}

impl CreateStore<'_> {
    pub async fn run(
        &self,
        database: &SqliteDatabase,
        deployer: &Deployer,
    ) -> Result<Service, String> {
        if !crate::infra::node::settings::buckets_enabled(database).await {
            return Err(garage::OFF.into());
        }
        let memory_limit = presets::parse(&self.asked.memory)?.unwrap_or(DEFAULT_PRESET);
        if !presets::LADDER.contains(&memory_limit) {
            return Err("that is not one of the sizes on offer".into());
        }
        if memory_limit < garage::FLOOR {
            return Err(format!(
                "a store is not started in {}: choose {} or more",
                presets::label(memory_limit),
                presets::label(garage::FLOOR)
            ));
        }
        let disk_limit = presets::parse_bytes(&self.asked.disk)?
            .ok_or("a store needs a disk size: what its buckets may hold together")?;
        let hostname = match self.asked.hostname.trim() {
            "" => self
                .derived(database)
                .await
                .ok_or("there is no domain to derive a name under, so the store needs one typed")?,
            typed => typed.to_string(),
        };
        let parsed = crate::domain::values::hostname::Hostname::parse(&hostname);
        if parsed.is_wildcard() {
            return Err(
                "a store's domain is one name, and its buckets are each a name under it".into(),
            );
        }
        let hostname = parsed.as_str().to_string();
        crate::infra::repositories::project_domain::refuse_a_foreign_name(
            database,
            &self.project.id,
            &hostname,
        )
        .await?;
        let sized = Sized {
            hostname,
            memory_limit,
            disk_limit,
        };
        let image = garage::image_for(garage::DEFAULT_VERSION)
            .ok_or("this node offers no version of the store's engine")?;
        let refused = |error: crate::domain::errors::PlatformError| error.to_string();
        let on = self.on(database).await?;
        let ceilings = crate::domain::entities::service::Ceilings {
            memory: sized.memory_limit,
            ..Default::default()
        };
        deployer
            .room_to_make(self.project, on.as_ref(), ceilings, Some(sized.disk_limit))
            .await?;

        let service = services::create_on(
            database,
            &self.project.id,
            &self.asked.name,
            &image,
            &[],
            on.as_ref().map(|node| node.id.as_str()),
            ceilings,
        )
        .await
        .map_err(refused)?;
        let made = self.fill(database, &service, &sized).await;
        if let Err(reason) = made {
            if let Err(error) = services::delete(database, &service.id).await {
                tracing::error!(service = %service.slug, %error, "could not take a refused store back");
            }
            return Err(reason);
        }

        let service = services::find(database, &service.id)
            .await
            .map_err(refused)?
            .ok_or("the store vanished as it was made")?;
        tracing::info!(
            service = %service.slug,
            memory = presets::label(sized.memory_limit),
            disk = presets::label(sized.disk_limit),
            "created a store of buckets"
        );
        Ok(service)
    }

    async fn derived(&self, database: &SqliteDatabase) -> Option<String> {
        let domain = crate::infra::node::settings::domain(database).await;
        let suffix = crate::infra::repositories::project_domain::public_domain_for(
            database,
            self.project,
            domain.as_deref(),
        )
        .await?;
        Some(crate::infra::deploy::dns::suggested_hostname(
            crate::domain::values::slug::Slug::of(&self.asked.name).as_str(),
            &self.project.slug,
            &suffix,
        ))
    }

    /// Where it runs, for good: the node is chosen here and nothing moves a
    /// store afterwards, as nothing moves a database's primary.
    async fn on(
        &self,
        database: &SqliteDatabase,
    ) -> Result<Option<crate::infra::network::Node>, String> {
        let id = self.asked.on.trim();
        if id.is_empty() {
            return Ok(None);
        }
        let node = crate::infra::network::find(database, id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or("no such node")?;
        if node.is_self {
            return Ok(None);
        }
        if !node
            .allows
            .contains(&crate::domain::values::capability::Capability::Store)
        {
            return Err(format!(
                "{} has not agreed to keep data for this node",
                node.name
            ));
        }
        if !crate::infra::network::errand::holds_stores(node.version.as_deref()) {
            return Err(format!(
                "{} runs {}, which does not know stores of buckets — it would refuse the store \
                 and it would wait there for ever. Update it to {} or later first",
                node.name,
                node.version
                    .as_deref()
                    .unwrap_or("a version it has not reported"),
                crate::infra::network::errand::STORES_SINCE
            ));
        }
        Ok(Some(node))
    }

    async fn fill(
        &self,
        database: &SqliteDatabase,
        service: &Service,
        sized: &Sized,
    ) -> Result<(), String> {
        let refused = |error: crate::domain::errors::PlatformError| error.to_string();
        services::set_kind(database, &service.id, Kind::Garage)
            .await
            .map_err(refused)?;
        services::set_memory_limit(database, &service.id, Some(sized.memory_limit))
            .await
            .map_err(refused)?;
        services::set_disk_limit(database, &service.id, Some(sized.disk_limit))
            .await
            .map_err(refused)?;
        volumes::create(
            database,
            &service.id,
            garage::DATA_VOLUME,
            garage::DATA_MOUNT,
        )
        .await
        .map_err(refused)?;
        object_stores::create(
            database,
            &ObjectStore {
                service_id: service.id.clone(),
                version: garage::DEFAULT_VERSION.to_string(),
                rpc_secret: rpc_secret(),
                admin_token: wabot::prelude::password::generate(40),
                domain: Some(sized.hostname.clone()),
                restored_from: None,
            },
        )
        .await
        .map_err(refused)?;
        AddServicePort {
            service,
            asked: &AddServicePortRequest {
                container_port: garage::S3_PORT,
                publish: false,
                hostname: sized.hostname.clone(),
                https: true,
                without_authority: false,
            },
        }
        .run(database)
        .await?;
        crate::infra::repositories::allowlists::set(
            database,
            &crate::domain::values::allowlist::Door::Service(service.id.clone()),
            &self.asked.allowlist,
        )
        .await
        .map_err(refused)
    }
}

fn rpc_secret() -> String {
    sha2::Sha256::digest(wabot::prelude::password::generate(48).as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn project() -> (SqliteDatabase, Project) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "shop")
            .await
            .expect("project");
        (database, project)
    }

    fn files() -> CreateStoreRequest {
        CreateStoreRequest {
            project: "shop".into(),
            name: "files".into(),
            hostname: "files.shop.example.com".into(),
            memory: String::new(),
            disk: "10 GB".into(),
            on: String::new(),
            allowlist: Default::default(),
        }
    }

    async fn made(
        database: &SqliteDatabase,
        project: &Project,
        asked: &CreateStoreRequest,
    ) -> Result<Service, String> {
        let deployer = Deployer::new(
            std::sync::Arc::new(database.clone()),
            &crate::infra::config::Config::default(),
        );
        CreateStore { project, asked }
            .run(database, &deployer)
            .await
    }

    #[tokio::test]
    async fn a_store_is_refused_while_the_node_has_not_turned_them_on() {
        let (database, project) = project().await;
        let refused = made(&database, &project, &files()).await.expect_err("off");
        assert_eq!(refused, garage::OFF);
        assert!(services::all(&database, Some(&project.id))
            .await
            .expect("services")
            .is_empty());
    }

    #[tokio::test]
    async fn a_store_under_its_floor_is_refused_with_the_size_it_takes() {
        let (database, project) = project().await;
        crate::infra::node::settings::set_buckets_enabled(&database, true)
            .await
            .expect("on");
        let asked = CreateStoreRequest {
            memory: (64 * 1024 * 1024).to_string(),
            ..files()
        };
        let refused = made(&database, &project, &asked)
            .await
            .expect_err("too small");
        assert!(
            refused.contains(&presets::label(garage::FLOOR)),
            "{refused}"
        );
    }

    async fn acme(memory: u64, disk: u64) -> (SqliteDatabase, Project) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let tenant = crate::infra::repositories::tenants::create(&database, "Acme")
            .await
            .expect("tenant");
        crate::infra::repositories::tenants::set_quota(
            &database,
            &tenant.id,
            Some(memory),
            None,
            Some(disk),
        )
        .await
        .expect("quota");
        let project =
            crate::infra::repositories::projects::create_for(&database, "shop", Some(&tenant.id))
                .await
                .expect("project");
        crate::infra::node::settings::set_buckets_enabled(&database, true)
            .await
            .expect("on");
        (database, project)
    }

    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * MB;

    /// Only the form for a plain service asked its organisation's quota: a
    /// store was made past a spent one, in memory and in disk, and started.
    #[tokio::test]
    async fn a_store_over_its_organisations_memory_is_not_made() {
        let (database, project) = acme(128 * MB, 100 * GB).await;
        let refused = made(&database, &project, &files())
            .await
            .expect_err("256 MB asked of 128");
        assert!(
            refused.starts_with("Acme has 128 MB to promise"),
            "{refused}"
        );
        assert!(services::all(&database, Some(&project.id))
            .await
            .expect("services")
            .is_empty());
    }

    #[tokio::test]
    async fn a_store_over_its_organisations_disk_is_not_made() {
        let (database, project) = acme(GB, 5 * GB).await;
        let refused = made(&database, &project, &files())
            .await
            .expect_err("10 GB asked of 5");
        assert!(
            refused.starts_with("Acme has 5.0 GB to promise"),
            "{refused}"
        );
        assert!(services::all(&database, Some(&project.id))
            .await
            .expect("services")
            .is_empty());
    }

    /// Nor was the node it goes on asked whether it had the room.
    #[tokio::test]
    async fn a_store_that_does_not_fit_where_it_would_run_is_not_made() {
        let (database, project) = project().await;
        crate::infra::node::settings::set_buckets_enabled(&database, true)
            .await
            .expect("on");
        crate::features::fixtures::far_node(
            &database,
            Some(crate::infra::network::errand::STORES_SINCE),
        )
        .await;
        let mut far = crate::infra::network::find(&database, "nd-far")
            .await
            .expect("query")
            .expect("the far node");
        far.capacity = Some(crate::infra::network::Capacity {
            memory_allocatable: 512 * MB,
            memory_committed: 384 * MB,
            cpu_allocatable: 1_000,
            cpu_committed: 0,
            unbounded: 0,
        });
        crate::infra::network::save(&database, &far)
            .await
            .expect("what it reported");
        let asked = CreateStoreRequest {
            on: "nd-far".into(),
            ..files()
        };

        let refused = made(&database, &project, &asked)
            .await
            .expect_err("128 MB left and 256 MB asked");
        assert!(
            refused.starts_with("far.example has 512 MB to promise"),
            "{refused}"
        );
        assert!(services::all(&database, Some(&project.id))
            .await
            .expect("services")
            .is_empty());
    }

    /// Without a name checked against DNS, the store would be a service
    /// nothing routes to, and the half-made rows would hold its slug.
    #[tokio::test]
    async fn a_name_dns_refuses_takes_the_whole_store_back() {
        let (database, project) = project().await;
        crate::infra::node::settings::set_buckets_enabled(&database, true)
            .await
            .expect("on");
        made(&database, &project, &files())
            .await
            .expect_err("no node answers for names in a test");
        assert!(services::all(&database, Some(&project.id))
            .await
            .expect("services")
            .is_empty());
    }

    /// A node older than stores reads the errand as an unknown kind and
    /// refuses it, and the store would wait there for ever.
    #[tokio::test]
    async fn a_store_is_not_sent_to_a_node_that_does_not_know_stores() {
        let (database, project) = project().await;
        crate::infra::node::settings::set_buckets_enabled(&database, true)
            .await
            .expect("on");
        crate::features::fixtures::far_node(&database, Some("0.37.0")).await;
        let asked = CreateStoreRequest {
            on: "nd-far".into(),
            ..files()
        };
        let refused = made(&database, &project, &asked).await.expect_err("old");
        assert!(
            refused.contains(crate::infra::network::errand::STORES_SINCE),
            "{refused}"
        );
        assert!(services::all(&database, Some(&project.id))
            .await
            .expect("services")
            .is_empty());
    }

    #[test]
    fn the_secret_is_what_garage_reads_and_differs_each_time() {
        let (one, two) = (rpc_secret(), rpc_secret());
        assert!(garage::is_rpc_secret(&one), "{one}");
        assert_ne!(one, two);
    }
}
