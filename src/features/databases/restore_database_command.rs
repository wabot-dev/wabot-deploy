use std::sync::Arc;

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::service::Service;
use crate::infra::backup::Restored;
use crate::infra::config::Config;
use crate::infra::deploy::Deployer;

/// **Into a copy, never over the original.** What this asks for is one
/// database's volume out of one backup, unpacked beside the original,
/// which goes on serving — nothing is taken away, and comparing the two
/// is most of what a recovery is.
pub struct RestoreDatabase<'a> {
    pub service: &'a Service,
    /// The moment to reach. Empty means as far as the archived log goes.
    pub at: &'a str,
    /// What to call the copy. Empty takes the default name.
    pub into: &'a str,
}

impl RestoreDatabase<'_> {
    pub async fn run(
        &self,
        database: &Arc<SqliteDatabase>,
        config: &Config,
        deployer: &Deployer,
    ) -> Result<Restored, String> {
        if !self.service.kind.is_database() {
            return Err("that service is not a managed database".into());
        }
        if let Some(node) =
            crate::infra::repositories::databases::primary_elsewhere(database, &self.service.id)
                .await
                .map_err(|error| error.to_string())?
        {
            return Err(format!(
                "it runs on {}, which takes its backups and archives its log — there is nothing \
                 of it on this machine to restore from",
                node.name
            ));
        }

        let refused = |error: crate::domain::errors::PlatformError| error.to_string();
        let row = crate::infra::repositories::databases::of_service(database, &self.service.id)
            .await
            .map_err(refused)?
            .ok_or("that service is not a managed database")?;
        let project =
            crate::infra::repositories::projects::find(database, &self.service.project_id)
                .await
                .map_err(refused)?
                .ok_or("no such project")?;
        deployer
            .room_to_make(
                &project,
                None,
                crate::infra::backup::restore_database_into::ceilings_of(&row, self.service),
                None,
            )
            .await?;

        crate::infra::backup::restore_one(
            config,
            database,
            &self.service.slug,
            (!self.at.is_empty()).then_some(self.at),
            (!self.into.is_empty()).then_some(self.into),
            None,
        )
        .await
        .map_err(|refusal| refusal.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::database::{Engine, Mode};
    use crate::features::databases::create_database_command::CreateDatabase;
    use crate::infra::repositories::{projects, services, tenants};

    const MB: u64 = 1024 * 1024;

    async fn acme_with_orders() -> (Arc<SqliteDatabase>, String, Service) {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let tenant = tenants::create(&database, "Acme").await.expect("tenant");
        let project = projects::create_for(&database, "shop", Some(&tenant.id))
            .await
            .expect("project");
        let (service, _) = CreateDatabase {
            project_id: &project.id,
            name: "orders",
            engine: Engine::Postgres,
            mode: Mode::Store,
            version: Engine::Postgres.default_version(),
            memory_limit: 256 * MB,
            image: None,
            on: None,
        }
        .run(&database)
        .await
        .expect("a database");
        (Arc::new(database), tenant.id, service)
    }

    async fn restored(
        database: &Arc<SqliteDatabase>,
        service: &Service,
    ) -> Result<Restored, String> {
        let deployer = Deployer::new(database.clone(), &Config::default());
        RestoreDatabase {
            service,
            at: "",
            into: "",
        }
        .run(database, &Config::default(), &deployer)
        .await
    }

    /// The copy is a second database beside the first, holding as much. It
    /// was made past a spent quota and a full node: on the VM node a
    /// PostgreSQL of 128 MB was restored and started with 2 MB left to
    /// promise (2026-12-22).
    #[tokio::test]
    async fn a_copy_its_organisation_has_no_room_for_is_refused_before_a_backup_is_looked_for() {
        let (database, tenant, service) = acme_with_orders().await;

        let without = restored(&database, &service)
            .await
            .expect_err("no backup holds it");
        assert!(!without.contains("to promise"), "{without}");

        tenants::set_quota(&database, &tenant, Some(256 * MB), None, None)
            .await
            .expect("quota");
        let refused = restored(&database, &service)
            .await
            .expect_err("256 MB held and 256 MB more asked of 256");
        assert!(
            refused.starts_with("Acme has 256 MB to promise"),
            "{refused}"
        );
        assert_eq!(
            services::all(&database, None)
                .await
                .expect("services")
                .len(),
            1,
            "no copy was made"
        );
    }
}
