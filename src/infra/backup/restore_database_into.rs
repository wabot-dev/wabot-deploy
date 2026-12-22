//! Unpack one database's volume beside the original, which goes on
//! serving.

use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::database::Database;
use crate::domain::entities::service::Service;
use crate::domain::errors::PlatformResult;
use crate::domain::policies::postgres;
use crate::infra::clock::now_ms;

/// What the copy is born holding: the original's memory, never under what
/// its engine starts in, and the CPU every service is born with.
///
/// Here because [`restore_into`] writes it and whoever asks a node for the
/// room has to ask for the same number before anything is written.
pub fn ceilings_of(
    source: &Database,
    original: &Service,
) -> crate::domain::entities::service::Ceilings {
    crate::domain::entities::service::Ceilings {
        memory: original
            .memory_limit
            .unwrap_or(0)
            .max(source.engine.floor()),
        ..Default::default()
    }
}

/// Make a database that will be restored into, rather than initialised.
///
/// **A new database, never the original rewound.** Rewinding is
/// irreversible — everything after the chosen moment is gone, which is
/// exactly what somebody looking for one dropped table does not want —
/// and it breaks the standbys, which are then ahead of their primary and
/// have to be seeded again. A copy leaves the original untouched: take
/// what you came for and throw the copy away.
///
/// Almost `create`, and the differences are the point:
///
/// * The **credentials are the original's**. A restored copy that
///   generated new ones would be a database nobody's connection string
///   opens, at the moment somebody is in a hurry.
/// * The **version is the original's**, because a data directory built
///   by 17 is not one 18 will open.
/// * So is the **image**, and it is not derived from the version: a
///   database made with its own image has files written by that image's
///   user under that image's C library, and the node's default for the
///   same version is a different user and a different collation.
/// * It is marked as recovering, so the deploy path unpacks and replays
///   rather than running `initdb` into an empty volume — which would
///   produce an empty database that looks exactly like a successful
///   restore.
pub async fn restore_into(
    database: &SqliteDatabase,
    source: &Database,
    original: &Service,
    project_id: &str,
    name: &str,
    // The backup directory it unpacks, and the moment it stops at.
    from: &str,
    target: Option<&str>,
) -> PlatformResult<(Service, Database)> {
    if !source.mode.keeps_data() {
        return Err(crate::domain::errors::PlatformError::Refused(format!(
            "{} is a cache: it keeps nothing, so no backup holds it",
            original.slug
        )));
    }
    let memory_limit = ceilings_of(source, original).memory;
    let service = crate::infra::repositories::services::create(
        database,
        project_id,
        name,
        &original.image,
        &[],
    )
    .await?;
    crate::infra::repositories::services::set_kind(database, &service.id, source.engine.kind())
        .await?;
    // **And who may connect is the original's**, for the reason the
    // credentials are: the clients that reach for the copy are the ones
    // that reached for the original.
    let allowlist = crate::infra::repositories::allowlists::of(
        database,
        &crate::domain::values::allowlist::Door::Service(original.id.clone()),
    )
    .await?;
    crate::infra::repositories::allowlists::set(
        database,
        &crate::domain::values::allowlist::Door::Service(service.id.clone()),
        &allowlist,
    )
    .await?;
    crate::infra::repositories::services::set_memory_limit(
        database,
        &service.id,
        Some(memory_limit),
    )
    .await?;
    crate::infra::repositories::volumes::create(
        database,
        &service.id,
        postgres::VOLUME,
        source.engine.data_mount(),
    )
    .await?;
    crate::infra::repositories::ports::create(
        database,
        &service.id,
        source.engine.port(),
        false,
        None,
        &[],
    )
    .await?;

    let row = Database {
        service_id: service.id.clone(),
        engine: source.engine,
        mode: source.mode,
        version: source.version.clone(),
        // The original's, so the string somebody already has opens it.
        admin_user: source.admin_user.clone(),
        admin_password: source.admin_password.clone(),
        database_name: source.database_name.clone(),
        replication_user: source.replication_user.clone(),
        replication_password: source.replication_password.clone(),
        primary_slot: 1,
        primary_endpoint: None,
        owner_domain: None,
        restored_from: Some(from.to_string()),
        recovery_target: target.map(str::to_string),
        replication_from: None,
        owner_name: None,
        owner_published: false,
    };

    let stored = row.clone();
    database
        .write(move |connection| {
            connection.execute(
                "INSERT INTO database \
                   (\"service_id\", \"engine\", \"version\", \"admin_user\", \
                    \"admin_password\", \"database_name\", \"replication_user\", \
                    \"replication_password\", \"primary_slot\", \"restored_from\", \
                    \"recovery_target\", \"created_at\", \"mode\") \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                (
                    stored.service_id,
                    stored.engine.as_str(),
                    stored.version,
                    stored.admin_user,
                    stored.admin_password,
                    stored.database_name,
                    stored.replication_user,
                    stored.replication_password,
                    stored.primary_slot,
                    stored.restored_from,
                    stored.recovery_target,
                    now_ms(),
                    stored.mode.as_str(),
                ),
            )?;
            Ok(())
        })
        .await?;

    Ok((service, row))
}

#[cfg(test)]
mod tests {
    use crate::domain::entities::database::Engine;
    use crate::features::databases::create_database_command::CreateDatabase;

    /// The copy used to take the node's default for the version, so a
    /// database made from `pgvector/pgvector` — Debian, its user 999 —
    /// would have been unpacked by and started under Alpine's, user 70,
    /// with another C library's idea of how text sorts.
    #[tokio::test]
    async fn a_restored_copy_runs_the_image_the_original_was_made_with() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "demo")
            .await
            .expect("project");
        let (original, row) = CreateDatabase {
            project_id: &project.id,
            name: "Vectors",
            engine: Engine::Postgres,
            version: "17",
            memory_limit: 256 * 1024 * 1024,
            image: Some("docker.io/pgvector/pgvector:pg17-trixie"),
            on: None,
            mode: crate::domain::entities::database::Mode::Store,
        }
        .run(&database)
        .await
        .expect("created");

        let (copy, copied) = super::restore_into(
            &database,
            &row,
            &original,
            &project.id,
            "vectors-restored",
            "/var/lib/wabot-deploy/backups/2026-11-01/volumes/abc",
            None,
        )
        .await
        .expect("restored");

        assert_eq!(copy.image, "docker.io/pgvector/pgvector:pg17-trixie");
        assert_eq!(copied.version, "17");
        let stored = crate::infra::repositories::services::find(&database, &copy.id)
            .await
            .expect("read")
            .expect("there");
        assert_eq!(stored.memory_limit, original.memory_limit);
    }

    #[tokio::test]
    async fn a_valkey_store_is_restored_as_a_store_and_a_cache_is_not_restored() {
        let database = crate::infra::db::open_in_memory().await.expect("open");
        let project = crate::infra::repositories::projects::create(&database, "demo")
            .await
            .expect("project");
        let made = |name, mode| CreateDatabase {
            project_id: &project.id,
            name,
            engine: Engine::Valkey,
            version: "9.1",
            memory_limit: 64 * 1024 * 1024,
            image: None,
            on: None,
            mode,
        };
        let (store, row) = made("Queue", crate::domain::entities::database::Mode::Store)
            .run(&database)
            .await
            .expect("store");
        let (_, copied) = super::restore_into(
            &database,
            &row,
            &store,
            &project.id,
            "queue-restored",
            "/backups/1/volumes/demo.queue",
            None,
        )
        .await
        .expect("restored");
        assert_eq!(copied.mode, crate::domain::entities::database::Mode::Store);

        let (cache, row) = made("Sessions", crate::domain::entities::database::Mode::Cache)
            .run(&database)
            .await
            .expect("cache");
        let refused = super::restore_into(
            &database,
            &row,
            &cache,
            &project.id,
            "sessions-restored",
            "/backups/1/volumes/demo.sessions",
            None,
        )
        .await
        .expect_err("nothing to restore");
        assert!(refused.to_string().contains("cache"), "{refused}");
    }

    /// An original with no ceiling was restored into 64 MB, which is under
    /// both floors — and for MySQL a copy the kernel kills on its first
    /// start, however it is tuned.
    #[tokio::test]
    async fn a_restored_copy_is_not_made_smaller_than_its_engine_takes() {
        for (engine, version, had) in [
            (Engine::Postgres, "17", None),
            (Engine::Postgres, "17", Some(64 * 1024 * 1024)),
            (Engine::Mysql, "8.4", None),
        ] {
            let database = crate::infra::db::open_in_memory().await.expect("open");
            let project = crate::infra::repositories::projects::create(&database, "demo")
                .await
                .expect("project");
            let (mut original, row) = CreateDatabase {
                project_id: &project.id,
                name: "Orders",
                engine,
                version,
                memory_limit: 256 * 1024 * 1024,
                image: None,
                on: None,
                mode: crate::domain::entities::database::Mode::Store,
            }
            .run(&database)
            .await
            .expect("created");
            original.memory_limit = had;

            let (copy, _) = super::restore_into(
                &database,
                &row,
                &original,
                &project.id,
                "orders-restored",
                "/var/lib/wabot-deploy/backups/2026-11-01/volumes/abc",
                None,
            )
            .await
            .expect("restored");

            let stored = crate::infra::repositories::services::find(&database, &copy.id)
                .await
                .expect("read")
                .expect("there");
            assert_eq!(
                stored.memory_limit,
                Some(engine.floor()),
                "{} from {had:?}",
                engine.as_str()
            );
        }
    }
}
