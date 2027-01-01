//! A database's users, written into its running primary.
//!
//! The instruction says them whole and this makes the server agree: said
//! twice it changes nothing, and a user it no longer names goes. Run by
//! the node holding the primary, with the engine's own client in a
//! container of the engine's own image — the reasons are `ask_slots`'.

use std::path::Path;

use crate::domain::entities::database::Engine;
use crate::domain::entities::database_user::Access;
use crate::domain::policies::postgres;
use crate::infra::deploy::logs;
use crate::infra::network::errand;
use crate::infra::runtime::client::Containerd;
use crate::infra::runtime::containers;
use crate::infra::runtime::spec::ContainerRequest;

/// Each try is a container's whole life, and a server that is starting
/// refuses for some seconds.
const BETWEEN_TRIES: std::time::Duration = std::time::Duration::from_secs(2);
const DEADLINE: std::time::Duration = std::time::Duration::from_secs(20);

pub const ONLY_POSTGRES: &str = "only PostgreSQL has users beside its administrator yet";

/// What the server is told, or why this engine cannot be told it.
/// `None` is nothing to tell: no users were said, or none are wanted of
/// an engine that has no way to hold one.
pub fn statements(said: &errand::Database) -> Result<Option<String>, String> {
    let Some(users) = &said.users else {
        return Ok(None);
    };
    match Engine::parse(&said.engine) {
        Engine::Postgres => {
            let users: Vec<(String, String, Access)> = users
                .iter()
                .map(|user| {
                    (
                        user.name.clone(),
                        user.password.clone(),
                        Access::kept(&user.access),
                    )
                })
                .collect();
            Ok(Some(postgres::users_script(
                &said.database_name,
                &said.admin_user,
                &users,
            )))
        }
        _ if users.is_empty() => Ok(None),
        _ => Err(ONLY_POSTGRES.to_string()),
    }
}

/// `tries` is how long a server that is still starting is waited for:
/// one for somebody waiting on a page, many after a deployment.
pub async fn write(
    data_dir: &Path,
    primary: &str,
    image: &str,
    address: &str,
    said: &errand::Database,
    tries: u32,
) -> Result<(), String> {
    let Some(statements) = statements(said)? else {
        return Ok(());
    };
    let client = Containerd::connect().await.map_err(|e| e.to_string())?;
    let writer = format!("{primary}.users");
    let request = ContainerRequest {
        command: postgres::apply_users(
            address,
            postgres::PORT,
            &said.admin_user,
            &said.database_name,
        ),
        env: vec![
            ("PGPASSWORD".to_string(), said.admin_password.clone()),
            (postgres::STATEMENTS_VARIABLE.to_string(), statements),
        ],
        ..Default::default()
    };

    let mut refused = String::new();
    for attempt in 0..tries.max(1) {
        if attempt > 0 {
            tokio::time::sleep(BETWEEN_TRIES).await;
        }
        let log = logs::prepare(data_dir, &writer).map_err(|e| e.to_string())?;
        let log = logs::uri(&log);
        let outcome = containers::run_to_completion(
            &client,
            &writer,
            image,
            &request,
            None,
            Some(&log),
            DEADLINE,
        )
        .await;
        let said_back = logs::tail(data_dir, &writer, 2_000).unwrap_or_default();
        logs::discard(data_dir, &writer);
        match outcome {
            Ok(0) => return Ok(()),
            Ok(code) => refused = format!("psql exited {code}: {}", said_back.trim()),
            Err(error) => refused = error.to_string(),
        }
    }
    Err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(engine: &str, users: Option<Vec<(&str, &str)>>) -> errand::Database {
        errand::Database {
            project: "shop".into(),
            service: "orders".into(),
            image: "docker.io/library/postgres:17-alpine".into(),
            registry: String::new(),
            username: None,
            secret: None,
            memory_limit: 128 << 20,
            engine: engine.into(),
            version: "17".into(),
            mode: "store".into(),
            database_name: "orders".into(),
            admin_user: "orders".into(),
            admin_password: "secret".into(),
            replication_user: "replicator".into(),
            replication_password: "secret".into(),
            primary: String::new(),
            slots: vec![1],
            primary_slot: 1,
            replication_from: Vec::new(),
            qualified_domain: None,
            name: None,
            published: false,
            running: true,
            cpu_millicores: None,
            disk_limit: None,
            log_timestamps: false,
            log_budget: None,
            afresh_since: None,
            users: users.map(|users| {
                users
                    .into_iter()
                    .map(|(name, access)| errand::DatabaseUser {
                        name: name.into(),
                        password: "pw".into(),
                        access: access.into(),
                    })
                    .collect()
            }),
        }
    }

    /// A node holding only a standby is told no users, and so is every
    /// node by an owner older than this: neither is a reason to drop the
    /// ones a primary has.
    #[test]
    fn nothing_said_about_users_touches_none_and_an_empty_list_takes_them_all() {
        assert_eq!(statements(&said("postgres", None)), Ok(None));
        let none = statements(&said("postgres", Some(Vec::new())))
            .expect("told")
            .expect("statements");
        assert!(none.contains("DROP ROLE"), "{none}");
        assert!(!none.contains("ALTER ROLE"), "{none}");
    }

    #[test]
    fn an_access_this_node_cannot_read_is_written_as_the_least() {
        let told = statements(&said("postgres", Some(vec![("svc_api", "owner")])))
            .expect("told")
            .expect("statements");
        assert!(
            told.contains("GRANT pg_read_all_data TO \"svc_api\""),
            "{told}"
        );
        assert!(!told.contains("GRANT pg_write_all_data"), "{told}");
    }

    #[test]
    fn an_engine_with_no_users_says_so_only_when_one_is_wanted() {
        assert_eq!(statements(&said("mysql", Some(Vec::new()))), Ok(None));
        assert_eq!(
            statements(&said("valkey", Some(vec![("svc_api", "read")]))),
            Err(ONLY_POSTGRES.to_string())
        );
    }
}
