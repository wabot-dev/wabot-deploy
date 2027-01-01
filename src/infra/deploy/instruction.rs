//! What a copy is started from: the instruction, on every node.
//!
//! A copy here used to be built from the owner's rows and a copy elsewhere
//! from the rows an errand wrote, so a setting the errand did not carry
//! worked on one node and silently not on the other. Ceilings, the release,
//! the ports, the volumes and the log's timestamps each went that way
//! (`docs/network.md`, phase 14), and a database's CPU ceiling and a
//! store's log settings after them (phase 15). Both are built from the
//! instruction now, the owner's from the one it builds for itself.

use sha2::{Digest, Sha256};

use crate::domain::entities::database::{Database, Engine, Mode};
use crate::domain::entities::object_store::ObjectStore;
use crate::domain::entities::service::Service;
use crate::domain::values::command_line::CommandLine;
use crate::infra::network::errand;

/// What a container was started from, written on it.
pub const LABEL: &str = "wabot.instruction";

/// What an instruction says that starts no container: which copies, and
/// whether; how it is pulled; and two reservations the node only counts.
/// Everything else is taken to matter, so a field added later replaces a
/// copy when it changes rather than being forgotten here.
const STARTS_NOTHING: &[&str] = &[
    "slots",
    "running",
    "username",
    "secret",
    "log_budget",
    "disk_limit",
];

/// The same for a database. **Its slots are not here**: a primary admits
/// the standbys beside it by a line in a file it reads when it starts, so
/// a copy added on its node restarts it, as every deployment used to.
/// Its users are, because they are written into the running server:
/// restarting a database to let one more reader in would cut every other.
const A_DATABASE_STARTS_NOTHING: &[&str] = &[
    "running",
    "username",
    "secret",
    "log_budget",
    "disk_limit",
    "users",
];

/// And for a store, whose buckets and keys are put into the running
/// Garage: restarting it to add a bucket would cut every upload in flight.
const A_STORE_STARTS_NOTHING: &[&str] = &[
    "slots",
    "running",
    "buckets",
    "keys",
    "log_budget",
    "disk_limit",
];

/// What this node starts a service's copies from, whatever kind it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Host(errand::Host),
    Database(errand::Database),
    Store(errand::Store),
}

impl Said {
    pub fn digest(&self) -> String {
        match self {
            Said::Host(said) => digest_of(said, STARTS_NOTHING),
            Said::Database(said) => digest_of(said, A_DATABASE_STARTS_NOTHING),
            Said::Store(said) => digest_of(said, A_STORE_STARTS_NOTHING),
        }
    }

    /// The service as this instruction describes it: see [`instructed`].
    pub fn service(&self, row: &Service) -> Service {
        match self {
            Said::Host(said) => instructed(row, said),
            Said::Database(said) => managed(
                row,
                Managed {
                    image: &said.image,
                    memory_limit: Some(said.memory_limit),
                    cpu_millicores: said.cpu_millicores,
                    disk_limit: said.disk_limit,
                    log_timestamps: said.log_timestamps,
                    log_budget: said.log_budget,
                },
            ),
            Said::Store(said) => managed(
                row,
                Managed {
                    image: &said.image,
                    memory_limit: said.memory_limit,
                    cpu_millicores: said.cpu_millicores,
                    disk_limit: said.disk_limit,
                    log_timestamps: said.log_timestamps,
                    log_budget: said.log_budget,
                },
            ),
        }
    }
}

/// One line saying what a copy was started from.
///
/// From the instruction as this version reads it, not as it arrived: a
/// node that has just been updated then finds that a copy started before
/// the update was started from less than it now understands, and replaces
/// it. Keys are written in order, so the line does not depend on how a
/// version happens to lay the struct out.
fn digest_of(said: &impl serde::Serialize, starts_nothing: &[&str]) -> String {
    let mut value = serde_json::to_value(said).unwrap_or_default();
    if let Some(fields) = value.as_object_mut() {
        for name in starts_nothing {
            fields.remove(*name);
        }
    }
    let mut line = String::new();
    canonical(&value, &mut line);
    format!("{:x}", Sha256::digest(line.as_bytes()))
}

fn canonical(value: &serde_json::Value, line: &mut String) {
    match value {
        serde_json::Value::Object(fields) => {
            let mut names: Vec<&String> = fields.keys().collect();
            names.sort();
            line.push('{');
            for name in names {
                line.push_str(&serde_json::Value::String(name.clone()).to_string());
                line.push(':');
                canonical(&fields[name], line);
                line.push(',');
            }
            line.push('}');
        }
        serde_json::Value::Array(items) => {
            line.push('[');
            for item in items {
                canonical(item, line);
                line.push(',');
            }
            line.push(']');
        }
        other => line.push_str(&other.to_string()),
    }
}

/// What a running container was started from, against what is said now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// Before containers were labelled. Left as it is by a boot, so the
    /// release that brought the label recreates nothing at its first
    /// start, and replaced by a deployment, as every deployment used to.
    Unlabelled,
    AsSaid,
    Otherwise,
}

pub fn started(labels: &std::collections::BTreeMap<String, String>, said: &Said) -> Started {
    match labels.get(LABEL) {
        None => Started::Unlabelled,
        Some(from) if from == &said.digest() => Started::AsSaid,
        Some(_) => Started::Otherwise,
    }
}

/// The service as its instruction describes it: who it is from its row,
/// and everything a copy is started with from what was said.
///
/// **Every field is written out, with no `..row`.** A field added to
/// `Service` does not compile here until somebody says which of the two it
/// is, and one a copy is started with has to be on the instruction to be
/// said — which is what makes it travel.
pub fn instructed(row: &Service, said: &errand::Host) -> Service {
    let words =
        |words: &Option<Vec<String>>| words.clone().and_then(|w| CommandLine::from_words(w).ok());
    Service {
        id: row.id.clone(),
        project_id: row.project_id.clone(),
        name: row.name.clone(),
        slug: row.slug.clone(),
        kind: row.kind,
        origin_node_id: row.origin_node_id.clone(),
        desired_state: row.desired_state,
        last_error: row.last_error.clone(),
        address: row.address.clone(),
        track_tag: row.track_tag.clone(),
        auto_deploy: row.auto_deploy,

        image: said.image.clone(),
        env: said.env.clone(),
        memory_limit: said.memory_limit,
        cpu_millicores: said.cpu_millicores,
        disk_limit: said.disk_limit,
        log_timestamps: said.log_timestamps,
        log_budget: said.log_budget,
        entrypoint: words(&said.entrypoint),
        command: words(&said.command),
    }
}

/// What a managed engine's instruction says a copy is started with.
struct Managed<'a> {
    image: &'a str,
    memory_limit: Option<u64>,
    cpu_millicores: Option<u32>,
    disk_limit: Option<u64>,
    log_timestamps: bool,
    log_budget: Option<u64>,
}

/// A managed engine's service as its instruction describes it, written
/// out for the reason [`instructed`] is. No form gives an engine an
/// environment or a command, so its instruction carries neither.
///
/// **Its CPU ceiling falls back to the row.** An owner older than phase
/// 15 says none, and the copy keeps the half core its row was born with
/// rather than losing its ceiling because its node was updated first.
fn managed(row: &Service, said: Managed<'_>) -> Service {
    Service {
        id: row.id.clone(),
        project_id: row.project_id.clone(),
        name: row.name.clone(),
        slug: row.slug.clone(),
        kind: row.kind,
        origin_node_id: row.origin_node_id.clone(),
        desired_state: row.desired_state,
        last_error: row.last_error.clone(),
        address: row.address.clone(),
        track_tag: row.track_tag.clone(),
        auto_deploy: row.auto_deploy,

        image: said.image.to_string(),
        env: Default::default(),
        memory_limit: said.memory_limit,
        cpu_millicores: said.cpu_millicores.or(row.cpu_millicores),
        disk_limit: said.disk_limit,
        log_timestamps: said.log_timestamps,
        log_budget: said.log_budget,
        entrypoint: None,
        command: None,
    }
}

/// The engine as a database's instruction describes it: the row a copy's
/// files are generated from, here and on every other node.
///
/// `kept` is what this node did to it and no instruction says: the backup
/// it was restored from. Everything else is read off the instruction, and
/// `databases::adopt` writes this same value on a node holding a copy, so
/// the row there cannot say something the instruction did not.
pub fn engine(service_id: &str, kept: Option<&Database>, said: &errand::Database) -> Database {
    let holds_the_primary = said.slots.contains(&said.primary_slot);
    Database {
        service_id: service_id.to_string(),
        restored_from: kept.and_then(|kept| kept.restored_from.clone()),
        recovery_target: kept.and_then(|kept| kept.recovery_target.clone()),

        engine: Engine::parse(&said.engine),
        mode: Mode::parse(&said.mode),
        version: said.version.clone(),
        admin_user: said.admin_user.clone(),
        admin_password: said.admin_password.clone(),
        database_name: said.database_name.clone(),
        replication_user: said.replication_user.clone(),
        replication_password: said.replication_password.clone(),
        primary_slot: said.primary_slot,
        primary_endpoint: (!holds_the_primary && !said.primary.is_empty())
            .then(|| said.primary.clone()),
        replication_from: holds_the_primary.then(|| said.replication_from.clone()),
        owner_name: said.name.clone(),
        owner_published: holds_the_primary && said.published,
        owner_domain: said.qualified_domain.clone(),
    }
}

/// The store as its instruction describes it: what Garage's files are
/// written from. `kept` is where this node restored it from.
pub fn store(kept: &ObjectStore, said: &errand::Store) -> ObjectStore {
    ObjectStore {
        service_id: kept.service_id.clone(),
        restored_from: kept.restored_from.clone(),

        version: said.version.clone(),
        rpc_secret: said.rpc_secret.clone(),
        admin_token: said.admin_token.clone(),
        domain: said.domain.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written out in full so a field added to the instruction does not
    /// compile until it is here, and `nothing_is_left_at_its_default`
    /// then wants it set.
    fn everything_said() -> errand::Host {
        errand::Host {
            project: "shared".into(),
            service: "web".into(),
            image: "hub.example.com/proj/app@sha256:aaa".into(),
            registry: "hub.example.com".into(),
            username: Some("errand".into()),
            secret: Some("s3cret".into()),
            env: [("A".to_string(), "1".to_string())].into(),
            port: Some(80),
            ports: vec![80, 22],
            slots: vec![1, 2],
            running: true,
            memory_limit: Some(128 << 20),
            cpu_millicores: Some(500),
            disk_limit: Some(1 << 30),
            entrypoint: Some(vec!["/bin/sh".into()]),
            command: Some(vec!["-c".into(), "run".into()]),
            volumes: vec![errand::KeptVolume {
                name: "data".into(),
                path: "/data".into(),
            }],
            log_timestamps: true,
            log_budget: Some(64 << 20),
            afresh_since: Some(1_700_000_000_000),
        }
    }

    fn digest(said: &errand::Host) -> String {
        Said::Host(said.clone()).digest()
    }

    fn said_otherwise(name: &str) -> errand::Host {
        let mut value = serde_json::to_value(everything_said()).expect("plain data");
        let field = value.get_mut(name).expect("a field of the instruction");
        *field = match field.take() {
            serde_json::Value::Bool(on) => (!on).into(),
            serde_json::Value::Number(number) => (number.as_u64().expect("unsigned") + 1).into(),
            serde_json::Value::String(text) => format!("{text}x").into(),
            serde_json::Value::Array(mut items) => {
                items.push(items[0].clone());
                items.into()
            }
            serde_json::Value::Object(mut fields) => {
                fields.insert("ANOTHER".into(), "1".into());
                fields.into()
            }
            serde_json::Value::Null => unreachable!("see `nothing_is_left_at_its_default`"),
        };
        serde_json::from_value(value).expect("still an instruction")
    }

    fn fields() -> Vec<String> {
        serde_json::to_value(everything_said())
            .expect("plain data")
            .as_object()
            .expect("an object")
            .keys()
            .cloned()
            .collect()
    }

    /// A field that is skipped when it says nothing is missing from what
    /// is written, and the test below would then never try it. The count
    /// is of the fields in `everything_said`, which the compiler keeps
    /// whole.
    #[test]
    fn nothing_is_left_at_its_default() {
        let value = serde_json::to_value(everything_said()).expect("plain data");
        let written = value.as_object().expect("an object");
        assert_eq!(written.len(), 20, "{:?}", written.keys());
        assert!(written.values().all(|said| !said.is_null()));
    }

    /// Read off the instruction rather than off a list of names: a field
    /// that starts a container and was forgotten would leave a copy
    /// running what its owner changed.
    #[test]
    fn whatever_else_is_said_replaces_the_copy_when_it_changes() {
        let started_from = digest(&everything_said());
        for name in fields() {
            let changed = digest(&said_otherwise(&name)) != started_from;
            assert_eq!(changed, !STARTS_NOTHING.contains(&name.as_str()), "{name}");
        }
    }

    /// The decision a deployment and a boot each make about a copy that
    /// is running, on values: a test cannot ask containerd.
    #[test]
    fn a_copy_is_known_by_what_it_was_started_from() {
        let said = Said::Host(everything_said());
        let labelled = |from: String| [(LABEL.to_string(), from)].into();
        let otherwise = |name: &str| Said::Host(said_otherwise(name));

        assert_eq!(started(&Default::default(), &said), Started::Unlabelled);
        assert_eq!(started(&labelled(said.digest()), &said), Started::AsSaid);
        assert_eq!(
            started(&labelled(said.digest()), &otherwise("afresh_since")),
            Started::Otherwise,
            "asked to start again"
        );
        assert_eq!(
            started(&labelled(said.digest()), &otherwise("slots")),
            Started::AsSaid,
            "another copy placed beside it"
        );
    }

    fn everything_said_of_a_database() -> errand::Database {
        errand::Database {
            project: "shop".into(),
            service: "orders".into(),
            image: "docker.io/library/postgres:17".into(),
            registry: "docker.io".into(),
            username: Some("errand".into()),
            secret: Some("s3cret".into()),
            memory_limit: 256 << 20,
            engine: "postgres".into(),
            version: "17".into(),
            mode: "cache".into(),
            database_name: "orders".into(),
            admin_user: "orders".into(),
            admin_password: "secret".into(),
            replication_user: "wabot_replication".into(),
            replication_password: "also-secret".into(),
            primary: "10.42.0.1:30002".into(),
            slots: vec![2, 3],
            primary_slot: 1,
            replication_from: vec!["10.42.0.7/32".into()],
            qualified_domain: Some("owner.example".into()),
            name: Some("orders.shop.owner.example".into()),
            published: true,
            running: true,
            cpu_millicores: Some(2000),
            disk_limit: Some(1 << 30),
            log_timestamps: true,
            log_budget: Some(64 << 20),
            afresh_since: Some(1_700_000_000_000),
            users: Some(vec![errand::DatabaseUser {
                name: "svc_api".into(),
                password: "pw".into(),
                access: "write".into(),
            }]),
        }
    }

    fn everything_said_of_a_store() -> errand::Store {
        errand::Store {
            project: "shop".into(),
            service: "files".into(),
            image: "docker.io/dxflrs/garage:v2".into(),
            version: "2".into(),
            memory_limit: Some(256 << 20),
            disk_limit: Some(10 << 30),
            rpc_secret: "ab".repeat(32),
            admin_token: "token".into(),
            domain: Some("files.example".into()),
            slots: vec![1],
            running: true,
            buckets: vec![errand::StoreBucket {
                name: "uploads".into(),
                max_size: 1 << 20,
                public: true,
                public_hostname: Some("cdn.example".into()),
                cors_origins: vec!["https://app.example".into()],
                expire_days: Some(30),
                abort_uploads_days: Some(7),
            }],
            keys: vec![errand::StoreKey {
                bucket: "uploads".into(),
                name: "web".into(),
                access_key_id: "GK1".into(),
                secret_key: "s".repeat(64),
                access: "read_only".into(),
            }],
            cpu_millicores: Some(2000),
            log_timestamps: true,
            log_budget: Some(64 << 20),
            afresh_since: Some(1_700_000_000_000),
        }
    }

    /// Every field of an engine's instruction changed in turn, as
    /// `said_otherwise` does for a plain service's.
    fn each_changed<T>(said: &T) -> Vec<(String, T)>
    where
        T: serde::Serialize + serde::de::DeserializeOwned,
    {
        let whole = serde_json::to_value(said).expect("plain data");
        whole
            .as_object()
            .expect("an object")
            .keys()
            .map(|name| {
                let mut value = whole.clone();
                let field = value.get_mut(name).expect("a field of the instruction");
                *field = match field.take() {
                    serde_json::Value::Bool(on) => (!on).into(),
                    serde_json::Value::Number(number) => {
                        (number.as_u64().expect("unsigned") + 1).into()
                    }
                    serde_json::Value::String(text) => format!("{text}x").into(),
                    serde_json::Value::Array(mut items) => {
                        items.push(items[0].clone());
                        items.into()
                    }
                    other => unreachable!("{name}: {other}"),
                };
                (
                    name.clone(),
                    serde_json::from_value(value).expect("still an instruction"),
                )
            })
            .collect()
    }

    /// A database's copy on another node was started again by every
    /// instruction that arrived, and one here by every deployment. What
    /// leaves it running is the same list a plain service has, less its
    /// slots: a standby added beside a primary restarts it, because the
    /// primary admits it by a file it reads at its start.
    #[test]
    fn a_database_is_replaced_by_whatever_changes_but_what_starts_nothing() {
        let said = everything_said_of_a_database();
        let changed = each_changed(&said);
        assert_eq!(changed.len(), 29, "a field is left at its default");
        let started_from = Said::Database(said).digest();
        for (name, otherwise) in changed {
            assert_eq!(
                Said::Database(otherwise).digest() != started_from,
                !A_DATABASE_STARTS_NOTHING.contains(&name.as_str()),
                "{name}"
            );
        }
    }

    /// The two lines the lists above exist for, said outright: the test
    /// before this one reads the lists, so it cannot tell a wrong one.
    #[test]
    fn a_standby_beside_a_primary_restarts_it_and_a_bucket_restarts_nothing() {
        let database = everything_said_of_a_database();
        let with_another = errand::Database {
            slots: vec![2, 3, 4],
            ..database.clone()
        };
        assert_ne!(
            Said::Database(database.clone()).digest(),
            Said::Database(with_another).digest()
        );
        let with_no_user = errand::Database {
            users: Some(Vec::new()),
            ..database.clone()
        };
        assert_eq!(
            Said::Database(database).digest(),
            Said::Database(with_no_user).digest(),
            "letting one more reader in cut every other"
        );

        let store = everything_said_of_a_store();
        let emptied = errand::Store {
            buckets: Vec::new(),
            keys: Vec::new(),
            ..store.clone()
        };
        assert_eq!(Said::Store(store).digest(), Said::Store(emptied).digest());
    }

    /// A store's buckets and keys go into the running Garage, so a change
    /// to them alone leaves its container.
    #[test]
    fn a_store_is_replaced_by_whatever_changes_but_its_contents() {
        let said = everything_said_of_a_store();
        let changed = each_changed(&said);
        assert_eq!(changed.len(), 17, "a field is left at its default");
        let started_from = Said::Store(said).digest();
        for (name, otherwise) in changed {
            assert_eq!(
                Said::Store(otherwise).digest() != started_from,
                !A_STORE_STARTS_NOTHING.contains(&name.as_str()),
                "{name}"
            );
        }
    }

    /// A database's copy on another node ran under the half core its row
    /// was born with whatever its owner set, wrote no timestamps and kept
    /// that node's own log budget.
    #[test]
    fn an_engines_copy_takes_its_ceilings_and_its_log_from_what_was_said() {
        let mut row = Service::new("pr-1", "orders", "docker.io/library/postgres:16", &[])
            .expect("a service");
        row.cpu_millicores = Some(500);
        row.memory_limit = Some(1);

        let wanted = Said::Database(everything_said_of_a_database()).service(&row);
        assert_eq!(wanted.id, row.id);
        assert_eq!(wanted.image, "docker.io/library/postgres:17");
        assert_eq!(wanted.memory_limit, Some(256 << 20));
        assert_eq!(wanted.cpu_millicores, Some(2000));
        assert_eq!(wanted.disk_limit, Some(1 << 30));
        assert!(wanted.log_timestamps);
        assert_eq!(wanted.log_budget, Some(64 << 20));

        let wanted = Said::Store(everything_said_of_a_store()).service(&row);
        assert_eq!(wanted.cpu_millicores, Some(2000));
        assert!(wanted.log_timestamps);

        let from_an_older_owner = errand::Database {
            cpu_millicores: None,
            ..everything_said_of_a_database()
        };
        assert_eq!(
            Said::Database(from_an_older_owner)
                .service(&row)
                .cpu_millicores,
            Some(500),
            "a ceiling nobody said anything about is kept"
        );
    }

    /// The engine row is the instruction read back: a node holding the
    /// primary follows nobody and is told who follows it, and one holding
    /// a standby is told where to follow and nothing about who else does.
    #[test]
    fn an_engine_is_what_its_instruction_says_and_where_this_node_restored_it_from() {
        let said = everything_said_of_a_database();
        let mut restored = engine("svc-1", None, &said);
        restored.restored_from = Some("/backups/1".into());
        restored.recovery_target = Some("2026-12-01".into());

        let standby = engine("svc-1", Some(&restored), &said);
        assert_eq!(standby.service_id, "svc-1");
        assert_eq!(standby.restored_from.as_deref(), Some("/backups/1"));
        assert_eq!(standby.recovery_target.as_deref(), Some("2026-12-01"));
        assert_eq!(standby.mode, Mode::Cache);
        assert_eq!(standby.primary_endpoint.as_deref(), Some("10.42.0.1:30002"));
        assert_eq!(standby.replication_from, None);
        assert!(!standby.owner_published);
        assert_eq!(
            standby.owner_name.as_deref(),
            Some("orders.shop.owner.example")
        );
        assert_eq!(standby.owner_domain.as_deref(), Some("owner.example"));

        let primary = engine(
            "svc-1",
            None,
            &errand::Database {
                slots: vec![1],
                primary: String::new(),
                ..said
            },
        );
        assert_eq!(primary.primary_endpoint, None);
        assert_eq!(
            primary.replication_from,
            Some(vec!["10.42.0.7/32".to_string()])
        );
        assert!(primary.owner_published);
        assert_eq!(primary.restored_from, None);
    }

    #[test]
    fn a_copy_takes_from_its_row_only_who_it_is() {
        let mut row =
            Service::new("pr-1", "web", "hub.example.com/proj/app:latest", &[]).expect("a service");
        row.memory_limit = Some(1);
        row.log_timestamps = false;
        row.env = [("ROW".to_string(), "1".to_string())].into();

        let wanted = instructed(&row, &everything_said());

        assert_eq!(wanted.id, row.id);
        assert_eq!(wanted.image, "hub.example.com/proj/app@sha256:aaa");
        assert_eq!(wanted.memory_limit, Some(128 << 20));
        assert!(wanted.log_timestamps);
        assert_eq!(wanted.env.get("ROW"), None);
        assert_eq!(wanted.env.get("A").map(String::as_str), Some("1"));
    }
}
