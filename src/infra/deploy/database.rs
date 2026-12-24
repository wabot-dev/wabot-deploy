//! What a database container needs beyond what a service's does.
//!
//! The arithmetic and the file contents are in `crate::domain::policies::postgres`,
//! which is pure and where the numbers can be argued with. This is the
//! half that touches the disk: it writes the two generated files and
//! says what to mount, what to pass and how much shared memory to give.
//!
//! ## Rewritten on every deployment
//!
//! Both files are built from the rows each time rather than kept. A
//! `pg_hba.conf` written when the database was created would not know
//! about the standby added this morning, and the failure for that is a
//! replication connection refused with a message about no matching
//! entry — which reads like a wrong password.

use std::path::{Path, PathBuf};

use crate::domain::entities::database::{Database, Engine};

use crate::domain::policies::presets;
use crate::domain::policies::{mysql, postgres, valkey};
use crate::infra::runtime::spec::BindMount;

/// Everything the deploy path adds to the request for this copy.
pub struct Preparation {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub mounts: Vec<BindMount>,
    pub shm_size: Option<u64>,
    /// Which copy this is. The deploy path reads it to decide whether
    /// anything has to happen *before* the container — a standby needs
    /// its volume seeded, a primary does not.
    pub role: postgres::Role,
    /// Where the primary answers, for the seed to dial. The same pair
    /// the conninfo is built from, kept apart because `pg_basebackup`
    /// takes a host and a port rather than a connection string.
    pub primary_endpoint: Option<(String, u16)>,
    /// What this copy unpacks before it starts, when it is being
    /// restored. Carried back out of `prepare` so the deploy path has
    /// the two directories without deriving them a second time.
    pub restoring: Option<Restoring>,
    /// The ceiling this copy is about to run at, which for a standby is
    /// also the thing its data directory has to be able to bear. Taken
    /// from here rather than recomputed by the caller: it is one of the
    /// arguments above, and two places deriving it is how they differ.
    pub max_connections: u32,
    /// The version the row was made as, which the image is asked to
    /// agree with before anything is started from it.
    pub version: String,
    pub memory_high: Option<u64>,
}

/// What this copy is, as the rows describe it.
pub struct Plan<'a> {
    pub data_dir: &'a Path,
    pub container_id: &'a str,
    pub database: &'a Database,
    pub role: postgres::Role,
    /// The ceiling the operator chose. A database always has one; the
    /// fallback is the smallest rung rather than "no limit", because an
    /// unbounded Postgres on a one-core node is the node.
    pub memory_limit: Option<u64>,
    /// The project's own `/24`, so containers beside it can connect.
    pub subnet: String,
    /// Every place a standby may dial in from, in CIDR form. One line
    /// each in `pg_hba.conf`.
    ///
    /// Not just the remote ones. A standby *here* arrives from the
    /// bridge gateway, because the `pg_basebackup` that seeds it runs in
    /// the host's network namespace — so the project's own subnet has to
    /// be in this list whenever a copy runs on this node. See
    /// `postgres::hba`, where the node taught this the hard way.
    pub replication_from: Vec<String>,
    /// Whether a port of the node reaches this, which decides whether
    /// `pg_hba.conf` admits a client from anywhere.
    pub published: bool,
    /// Where a standby dials its primary: the primary node's overlay
    /// address, or this node's bridge when both are here. `None` on the
    /// primary itself.
    ///
    /// A host and a port rather than a connection string, because the
    /// two things that need it want different shapes — the server takes
    /// `primary_conninfo`, `pg_basebackup` takes `--host --port` — and
    /// one of them building the other's is how they drift.
    pub primary: Option<(String, u16)>,
    /// Whether this node keeps the write-ahead log for point-in-time
    /// recovery.
    ///
    /// A decision of the node's rather than the database's, because what
    /// it costs is the node's disk — and because the failure it can
    /// cause is the node's too: Postgres will not delete a segment it
    /// has not archived, so an archive that cannot be written fills the
    /// disk and stops the database. See `postgres::archive_command`.
    pub archiving: bool,
    /// What this copy unpacks and replays, when it is being restored
    /// into rather than initialised.
    pub restoring: Option<Restoring>,
}

/// Where a restore reads from.
///
/// Two directories, because they live under different roots: the base
/// backup under `backups/` and the archive under `wal/`. The caller
/// connects them: the backup layout puts the container id at the end of
/// one path and `archive_dir` keys the other on the service — see
/// `prepare_engine`, where that derivation is named.
#[derive(Debug, Clone)]
pub struct Restoring {
    /// The backup directory holding `base.tar.gz` and `pg_wal.tar.gz`.
    pub base: PathBuf,
    /// The **original** database's archive, mounted read-only.
    pub archive: PathBuf,
    /// The moment to stop at. `None` is "as far as the log goes", which
    /// is what a node being rebuilt wants.
    pub target: Option<String>,
}

impl Plan<'_> {
    fn limit(&self) -> u64 {
        self.memory_limit.unwrap_or(presets::SMALLEST)
    }
}

/// Write what this copy reads, and say what it needs.
pub fn prepare(plan: &Plan<'_>) -> std::io::Result<Preparation> {
    match plan.database.engine {
        Engine::Mysql => prepare_mysql(plan),
        Engine::Valkey => prepare_valkey(plan),
        Engine::Postgres | Engine::Unknown => prepare_postgres(plan),
    }
}

fn prepare_valkey(plan: &Plan<'_>) -> std::io::Result<Preparation> {
    let conf = config_dir(plan.data_dir, plan.container_id);
    std::fs::create_dir_all(&conf)?;
    std::fs::write(
        conf.join(valkey::CONFIG_FILE),
        valkey::config(plan.database.mode, plan.limit(), postgres::CONFIG_MOUNT),
    )?;
    std::fs::write(
        conf.join(valkey::ACL_FILE),
        valkey::acl(
            &plan.database.admin_user,
            &plan.database.admin_password,
            &plan.database.replication_user,
            &plan.database.replication_password,
        ),
    )?;

    let volume = valkey_volume(plan.data_dir, plan.container_id);
    let mut mounts = vec![BindMount {
        source: conf,
        destination: postgres::CONFIG_MOUNT.to_string(),
        read_only: true,
    }];
    // A cache has no volume to keep data in, and its certificate is still
    // written where a volume would be: mounted for that alone, and it writes
    // nothing beside it.
    if !plan.database.mode.keeps_data() {
        std::fs::create_dir_all(&volume)?;
        mounts.push(BindMount {
            source: volume.clone(),
            destination: valkey::DATA_MOUNT.to_string(),
            read_only: false,
        });
    }

    if plan.database.mode.keeps_data() {
        let pending = volume.join(valkey::PENDING_IMPORT);
        if pending.exists() {
            seed_valkey(&volume, &pending)?;
            std::fs::remove_file(&pending)?;
        } else if let Some(restoring) = &plan.restoring {
            if !valkey_seeded(&volume) {
                let resting = restoring.base.join(postgres::VOLUME).join(valkey::AOF_DIR);
                match resting.is_dir() {
                    true => seed_valkey_at_rest(&volume, &resting)?,
                    false => seed_valkey(&volume, &restoring.base.join(valkey::DUMP_FILE))?,
                }
            }
        }
    }

    Ok(Preparation {
        args: vec![format!(
            "{}/{}",
            postgres::CONFIG_MOUNT,
            valkey::CONFIG_FILE
        )],
        env: Vec::new(),
        mounts,
        shm_size: None,
        role: plan.role,
        primary_endpoint: None,
        restoring: None,
        max_connections: valkey::MAX_CLIENTS,
        version: plan.database.version.clone(),
        memory_high: Some(valkey::memory_high(plan.limit())),
    })
}

/// Make the AOF start from one RDB, replacing whatever AOF was there.
///
/// Built beside the old one and renamed over it, and the source is removed
/// by the caller only afterwards: a deployment that stops part way finds the
/// source still there and does it again.
fn seed_valkey(volume: &Path, rdb: &Path) -> std::io::Result<()> {
    replace_aof(volume, |fresh| {
        std::fs::copy(rdb, fresh.join(valkey::AOF_BASE))?;
        std::fs::write(fresh.join(valkey::AOF_MANIFEST), valkey::manifest())
    })
}

/// The AOF of a copy that was not running, whole: its base and what was
/// appended after it, under the manifest that names them.
fn seed_valkey_at_rest(volume: &Path, aof: &Path) -> std::io::Result<()> {
    replace_aof(volume, |fresh| {
        for entry in std::fs::read_dir(aof)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                std::fs::copy(entry.path(), fresh.join(entry.file_name()))?;
            }
        }
        Ok(())
    })
}

fn replace_aof(
    volume: &Path,
    fill: impl FnOnce(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let fresh = volume.join(format!("{}.new", valkey::AOF_DIR));
    remove_dir_if_there(&fresh)?;
    std::fs::create_dir_all(&fresh)?;
    private(&fresh, 0o700)?;
    fill(&fresh)?;
    for entry in std::fs::read_dir(&fresh)? {
        private(&entry?.path(), 0o600)?;
    }
    remove_dir_if_there(&volume.join(valkey::AOF_DIR))?;
    remove_file_if_there(&volume.join(valkey::DUMP_FILE))?;
    std::fs::rename(&fresh, volume.join(valkey::AOF_DIR))
}

/// The modes Valkey gives its own files, under the entrypoint's umask. A
/// copy keeps its source's, and a backup's dump is readable by anyone on
/// the machine.
fn private(path: &Path, mode: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

fn remove_dir_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn valkey_seeded(volume: &Path) -> bool {
    volume
        .join(valkey::AOF_DIR)
        .join(valkey::AOF_MANIFEST)
        .exists()
}

fn valkey_volume(data_dir: &Path, container_id: &str) -> PathBuf {
    crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
}

/// Whether a restore into this copy has put its backup in place, after which
/// the backup is nothing to it and a retention pass may remove it.
pub fn valkey_restored(data_dir: &Path, container_id: &str) -> bool {
    valkey_seeded(&valkey_volume(data_dir, container_id))
}

/// Leave a dump for this copy's next deployment to start from.
///
/// Written under another name and renamed, so a deployment never reads half
/// of one.
pub fn place_valkey_import(data_dir: &Path, container_id: &str, rdb: &Path) -> std::io::Result<()> {
    let volume = valkey_volume(data_dir, container_id);
    let part = volume.join(format!("{}.part", valkey::PENDING_IMPORT));
    std::fs::copy(rdb, &part)?;
    private(&part, 0o600)?;
    std::fs::rename(&part, volume.join(valkey::PENDING_IMPORT))
}

fn prepare_mysql(plan: &Plan<'_>) -> std::io::Result<Preparation> {
    let conf = config_dir(plan.data_dir, plan.container_id);
    let init = init_dir(plan.data_dir, plan.container_id);
    std::fs::create_dir_all(&conf)?;
    std::fs::create_dir_all(&init)?;

    std::fs::write(
        init.join("010-wabot-node.sql"),
        mysql::init_script(
            &plan.database.replication_user,
            &plan.database.replication_password,
        ),
    )?;

    let mut mounts = vec![
        BindMount {
            source: conf,
            destination: postgres::CONFIG_MOUNT.to_string(),
            read_only: true,
        },
        BindMount {
            source: init.clone(),
            destination: postgres::INIT_MOUNT.to_string(),
            read_only: true,
        },
    ];

    let script = init.join("020-wabot-restore.sh");
    match &plan.restoring {
        Some(restoring) => {
            // Initialised and never marked is a load that stopped part
            // way, and the entrypoint would start it as it is.
            if mysql_initialised(plan.data_dir, plan.container_id) {
                discard_mysql_data(plan.data_dir, plan.container_id)?;
            }
            let resting = restoring.base.join(postgres::VOLUME);
            match resting.join(mysql::INITIALISED).is_dir() {
                true => {
                    seed_mysql_at_rest(
                        &mysql_data(plan.data_dir, plan.container_id),
                        &resting.join(mysql::DATA_DIR),
                    )?;
                    remove_file_if_there(&script)?;
                }
                false => {
                    std::fs::write(&script, mysql::restore_script())?;
                    mounts.push(BindMount {
                        source: restoring.base.clone(),
                        destination: mysql::BASE_MOUNT.to_string(),
                        read_only: true,
                    });
                }
            }
        }
        None => remove_file_if_there(&script)?,
    }

    Ok(Preparation {
        args: mysql::arguments(plan.limit()),
        env: mysql::environment(
            &plan.database.admin_user,
            &plan.database.admin_password,
            &plan.database.database_name,
        ),
        mounts,
        shm_size: None,
        role: plan.role,
        primary_endpoint: None,
        // Nothing to unpack before the server starts: the entrypoint
        // loads the dump itself, from the script written above.
        restoring: None,
        max_connections: mysql::tuning(plan.limit()).max_connections,
        version: plan.database.version.clone(),
        memory_high: None,
    })
}

/// Whether a restore into this copy finished.
///
/// Asked of the volume rather than of the row, because the row says
/// "restored from" for ever and the load either happened in this
/// directory or it did not.
pub fn mysql_restored(data_dir: &Path, container_id: &str) -> bool {
    mysql_data(data_dir, container_id)
        .join(mysql::RESTORED_MARK)
        .exists()
}

fn mysql_initialised(data_dir: &Path, container_id: &str) -> bool {
    crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
        .join(mysql::INITIALISED)
        .is_dir()
}

/// The data directory of a copy that was not running, as it lay. Built
/// beside the place it goes and marked before it is moved there, so a
/// deployment that stops part way leaves nothing a server would start on.
fn seed_mysql_at_rest(data: &Path, resting: &Path) -> std::io::Result<()> {
    let fresh = data.with_extension("new");
    remove_dir_if_there(&fresh)?;
    crate::infra::backup::copy_tree(resting, &fresh)?;
    std::fs::write(fresh.join(mysql::RESTORED_MARK), "")?;
    remove_dir_if_there(data)?;
    std::fs::rename(&fresh, data)
}

fn remove_file_if_there(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn discard_mysql_data(data_dir: &Path, container_id: &str) -> std::io::Result<()> {
    match std::fs::remove_dir_all(mysql_data(data_dir, container_id)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn mysql_data(data_dir: &Path, container_id: &str) -> PathBuf {
    crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
        .join(mysql::DATA_DIR)
}

fn prepare_postgres(plan: &Plan<'_>) -> std::io::Result<Preparation> {
    let conf = config_dir(plan.data_dir, plan.container_id);
    let init = init_dir(plan.data_dir, plan.container_id);
    std::fs::create_dir_all(&conf)?;
    std::fs::create_dir_all(&init)?;

    std::fs::write(
        conf.join("pg_hba.conf"),
        postgres::hba(
            &plan.subnet,
            &plan.database.replication_user,
            &plan.replication_from,
            plan.published,
        ),
    )?;

    // Runs once, when the data directory is created, and is ignored
    // ever after — so writing it on every deployment costs a file and
    // means a database made before any of this existed would still get
    // its replication role if it were ever initialised again.
    std::fs::write(
        init.join("010-wabot-replication.sql"),
        postgres::init_script(
            &plan.database.replication_user,
            &plan.database.replication_password,
        ),
    )?;

    let args = match plan.role {
        postgres::Role::Primary => postgres::primary_arguments(plan.limit(), plan.archiving),
        // Replaying an archive to a moment. Never archiving of its own —
        // see `postgres::recovery_arguments`, where the other half of
        // that rule is the read-only mount.
        postgres::Role::Restoring => postgres::recovery_arguments(
            plan.limit(),
            plan.restoring
                .as_ref()
                .and_then(|restoring| restoring.target.as_deref()),
        ),
        postgres::Role::Standby => postgres::standby_arguments(
            plan.limit(),
            // A standby with nowhere to dial would come up as a
            // primary of its own and start accepting writes into a
            // copy of somebody's data. An empty conninfo makes
            // Postgres refuse to start instead, which is the outcome
            // to want — and the caller refuses before reaching here.
            &plan
                .primary
                .as_ref()
                .map(|(host, port)| {
                    postgres::conninfo(
                        host,
                        *port,
                        &plan.database.replication_user,
                        &plan.database.replication_password,
                    )
                })
                .unwrap_or_default(),
            &postgres::slot_name(slot_of(plan.container_id)),
        ),
    };

    // The environment is the primary's alone. A standby's data
    // directory arrives from the base backup with the users already in
    // it, so the entrypoint finds `PG_VERSION` and never runs `initdb`.
    // Somewhere for the finished log to go, made before the container
    // that will write to it — a bind of a directory that is not there
    // fails inside the shim, where the message is about a mount rather
    // than about the directory nobody created.
    if plan.archiving {
        std::fs::create_dir_all(archive_dir(plan.data_dir, &plan.database.service_id))?;
    }

    let env = match plan.role {
        postgres::Role::Primary => postgres::environment(
            &plan.database.admin_user,
            &plan.database.admin_password,
            &plan.database.database_name,
            &plan.database.version,
            plan.limit(),
        )
        .into_iter()
        .collect(),
        // `PGDATA` still, because the entrypoint uses it to find the
        // directory it is not going to initialise. The same for a
        // restore, whose directory arrives from a base backup.
        postgres::Role::Standby | postgres::Role::Restoring => {
            vec![("PGDATA".to_string(), postgres::PGDATA.to_string())]
        }
    };

    Ok(Preparation {
        args,
        env,
        mounts: {
            let mut mounts = vec![
                BindMount {
                    source: conf,
                    destination: postgres::CONFIG_MOUNT.to_string(),
                    read_only: true,
                },
                BindMount {
                    source: init,
                    destination: postgres::INIT_MOUNT.to_string(),
                    read_only: true,
                },
            ];
            // Writable, and outside the volume: the archive has to
            // outlive the data directory it came from, or a restore
            // would be reading the log out of the thing it is
            // restoring.
            if plan.archiving {
                mounts.push(BindMount {
                    source: archive_dir(plan.data_dir, &plan.database.service_id),
                    destination: postgres::ARCHIVE_MOUNT.to_string(),
                    read_only: false,
                });
            }
            // A restore reads somebody else's archive, and **read-only**
            // is half the rule that keeps it from damaging what it is
            // restoring from. The other half is `archive_mode=off` in
            // its arguments: a promoted copy starts a new timeline, and
            // archiving that into the original's directory would put a
            // second history beside the first.
            if let Some(restoring) = &plan.restoring {
                mounts.push(BindMount {
                    source: restoring.base.clone(),
                    destination: postgres::BASE_MOUNT.to_string(),
                    read_only: true,
                });
                mounts.push(BindMount {
                    source: restoring.archive.clone(),
                    destination: postgres::ARCHIVE_MOUNT.to_string(),
                    read_only: true,
                });
            }
            mounts
        },
        shm_size: Some(presets::shm_for(plan.limit())),
        role: plan.role,
        primary_endpoint: plan.primary.clone(),
        restoring: plan.restoring.clone(),
        max_connections: postgres::tuning(plan.limit()).max_connections,
        version: plan.database.version.clone(),
        memory_high: None,
    })
}

/// Where the server's certificate and key live on the node.
pub fn tls_dir(data_dir: &Path, container_id: &str) -> PathBuf {
    crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
        .join("tls")
}

/// Put the certificate where the server will read it.
///
/// Written on every deployment from whatever the certificate store
/// holds for this name — so a renewal reaches the database by the same
/// path that put the first one there, and there is no second place a
/// certificate can be.
///
/// The key is `0600` here and the ownership is somebody else's problem:
/// see [`tls_owner_is_wrong`], because Postgres will not start unless it
/// can read it.
pub fn write_tls(
    data_dir: &Path,
    container_id: &str,
    cert_pem: &str,
    key_pem: &str,
) -> std::io::Result<PathBuf> {
    let dir = tls_dir(data_dir, container_id);
    std::fs::create_dir_all(&dir)?;

    // Whoever owns these already. Writing makes a file root's again, so
    // a renewal would hand the server a key it cannot read — the same
    // failure as the first placement, arriving weeks later when nobody
    // is looking. The first placement learns the user by asking the
    // image; every one after it reads the answer back off the disk.
    let owner = existing_owner(&dir);

    for (name, contents, mode) in [
        ("server.crt", cert_pem, 0o644),
        ("server.key", key_pem, 0o600),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, contents)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))?;
            if let Some((uid, gid)) = owner {
                std::os::unix::fs::chown(&path, Some(uid), Some(gid))?;
            }
        }
        let _ = mode;
    }
    Ok(dir)
}

/// The certificate this copy's server was last given.
///
/// Apart from the file it reads because a server that has to be asked to
/// reread it — MySQL — keeps the old one when the asking fails, and a
/// renewal pass comparing the file would then never ask again.
pub fn handed_over(data_dir: &Path, container_id: &str) -> PathBuf {
    tls_dir(data_dir, container_id).join("handed-over.crt")
}

pub fn record_handed_over(data_dir: &Path, container_id: &str, cert_pem: &str) {
    let path = handed_over(data_dir, container_id);
    if let Err(error) = std::fs::write(&path, cert_pem) {
        // The cost is one more reload in a quarter of an hour.
        tracing::warn!(file = %path.display(), %error, "recording a certificate handed over");
    }
}

/// Who owns this copy's TLS directory, when somebody already does.
///
/// `None` before the first `chown`, and `None` for root — which is the
/// same answer, because root owning it is what the one-shot exists to
/// change.
#[cfg(unix)]
fn existing_owner(dir: &Path) -> Option<(u32, u32)> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(dir.join("server.key")).ok()?;
    match metadata.uid() {
        0 => None,
        uid => Some((uid, metadata.gid())),
    }
}

#[cfg(not(unix))]
fn existing_owner(_dir: &Path) -> Option<(u32, u32)> {
    None
}

/// Whether the key is still owned by whoever the node wrote it as.
///
/// Postgres reads its key as its own unprivileged user and refuses to
/// start when it cannot: *"private key file has wrong owner"*, or an
/// `EACCES` that reads like the file is missing. Every file this node
/// writes belongs to root.
///
/// Answering "which user" by guessing is how this breaks on the next
/// image: it is 70 on the alpine variant and 999 on the debian one. So
/// nothing here guesses — the *image* is asked, once, by a one-shot
/// container that runs `chown`, and after that the directory itself
/// records the answer. This returns whether that is still needed.
#[cfg(unix)]
pub fn tls_owner_is_wrong(data_dir: &Path, container_id: &str) -> bool {
    root_owns(&tls_dir(data_dir, container_id).join("server.key"))
}

/// Whether the archive directory is one the server can write to.
///
/// **The same fault as the key, one directory over.** The node makes
/// this as root and the server runs as `postgres`, so an archive command
/// that is correct in every other way fails with exit code 1 and no
/// explanation — Postgres reports that the command failed and not what
/// the shell thought of it.
///
/// Found on the node, and only there: the mount was right, the command
/// was right, `archive_mode` was on, and `pg_stat_archiver` said nothing
/// had ever been tried until a segment was forced. Then: `archive
/// command failed with exit code 1`.
#[cfg(unix)]
pub fn archive_owner_is_wrong(data_dir: &Path, service_id: &str) -> bool {
    root_owns(&archive_dir(data_dir, service_id))
}

#[cfg(not(unix))]
pub fn archive_owner_is_wrong(_data_dir: &Path, _service_id: &str) -> bool {
    false
}

/// Whether root still owns this, which is the same as saying the server
/// cannot write it.
#[cfg(unix)]
fn root_owns(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match std::fs::metadata(path) {
        Ok(metadata) => metadata.uid() == 0,
        // Nothing to own yet.
        Err(_) => false,
    }
}

#[cfg(not(unix))]
pub fn tls_owner_is_wrong(_data_dir: &Path, _container_id: &str) -> bool {
    false
}

/// Whether this copy's volume already holds a database.
///
/// The same question the image's entrypoint asks — is there a
/// `PG_VERSION` — so the node and the image cannot disagree about
/// whether a data directory needs initialising. "Is the directory
/// empty" is a different question with a different answer on any mount
/// that has a `lost+found` in it.
pub fn seeded(data_dir: &Path, container_id: &str) -> bool {
    crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
        .join(postgres::PGDATA_DIR)
        .join(postgres::VERSION_FILE)
        .exists()
}

/// Whether this copy's volume holds a database, by the file its engine's
/// own start reads to know.
pub fn holds_data(engine: Engine, data_dir: &Path, container_id: &str) -> bool {
    crate::infra::repositories::volumes::root(data_dir)
        .join(container_id)
        .join(engine.resting_file())
        .exists()
}

/// Copy the files of a database nothing is running on, as they lie, and
/// say how much they hold; `None` when it holds no database yet.
///
/// The caller has asked the runtime that nothing runs on them: with
/// nothing writing, a file copy is what the engine left, which it opens.
pub fn copy_at_rest(
    engine: Engine,
    data_dir: &Path,
    container_id: &str,
    into: &Path,
) -> std::io::Result<Option<u64>> {
    if !holds_data(engine, data_dir, container_id) {
        return Ok(None);
    }
    let from = crate::infra::repositories::volumes::root(data_dir).join(container_id);
    crate::infra::backup::copy_tree(&from, into).map(Some)
}

/// What a standby's data directory was last able to run at.
///
/// One number, `max_connections`, beside the volume rather than inside
/// `pgdata` — a base backup overwrites everything in there.
const CEILING_FILE: &str = ".wabot-max-connections";

/// Whether this volume can still be started at `max_connections`.
///
/// **The failure this exists for**: a standby refuses to start when
/// `max_connections` is lower than the primary's value *recorded in the
/// write-ahead log it has yet to replay* — not the primary's value now.
/// So lowering a database's memory takes both copies down a rung, the
/// primary restarts happily at the new one, and the standby aborts
/// recovery for ever:
///
/// ```text
/// FATAL: recovery aborted because of insufficient parameter settings
/// DETAIL: max_connections = 10 is a lower setting than on the primary
///         server, where its value was 40.
/// ```
///
/// It cannot get past the record that says so, and nothing it replays
/// afterwards can help, so the directory is finished. A fresh base
/// backup from the primary — which is already at the new rung — has no
/// such record in it.
///
/// Asked of the volume rather than worked out from what changed, which
/// is this node's rule everywhere else: the machine holding a copy may
/// have been switched off when the operator lowered the rung, and an
/// errand that arrives days later has to reach the same answer.
///
/// A volume with no record is one seeded before this was written. It is
/// left alone and given a record from here on — a full copy of every
/// standby on the node at the next deployment is a worse answer than
/// the one case somebody has already reported.
pub fn outgrown(data_dir: &Path, container_id: &str, max_connections: u32) -> bool {
    let Some(before) = recorded_ceiling(data_dir, container_id) else {
        return false;
    };
    before > max_connections
}

fn ceiling_path(data_dir: &Path, container_id: &str) -> PathBuf {
    crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
        .join(CEILING_FILE)
}

fn recorded_ceiling(data_dir: &Path, container_id: &str) -> Option<u32> {
    std::fs::read_to_string(ceiling_path(data_dir, container_id))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Record what this copy is being started at, for the next deployment
/// to compare against.
pub fn record_ceiling(data_dir: &Path, container_id: &str, max_connections: u32) {
    let path = ceiling_path(data_dir, container_id);
    if let Err(error) = std::fs::write(&path, max_connections.to_string()) {
        // Not fatal: the worst it costs is the comparison above, and a
        // deployment that failed because of a note beside a volume
        // would be the wrong trade entirely.
        tracing::warn!(file = %path.display(), %error, "recording a copy's connection ceiling");
    }
}

/// Throw away a standby's data directory so the next deployment seeds
/// it again.
///
/// The volume itself stays, and so does everything beside `pgdata` in
/// it. **Only ever a standby**: it holds a copy of the primary and
/// nothing of its own, which is what makes this safe here and unsafe
/// one directory over.
pub fn discard_standby_data(data_dir: &Path, container_id: &str) -> std::io::Result<()> {
    let pgdata =
        crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
            .join("pgdata");
    match std::fs::remove_dir_all(&pgdata) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Make a standby follow rather than accept writes.
///
/// Written from the rows on every deployment, not left behind by
/// `pg_basebackup -R`. The role is what the rows say it is; a file in
/// the volume is what it was the last time somebody looked.
pub fn write_standby_signal(data_dir: &Path, container_id: &str) -> std::io::Result<()> {
    let pgdata =
        crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
            .join("pgdata");
    std::fs::write(pgdata.join(postgres::STANDBY_SIGNAL), b"")
}

/// Throw away the generated files for one copy.
///
/// Unlike a volume, these hold nothing anybody would want back: they
/// are rebuilt from the rows at the next deployment. They still go with
/// the container rather than accumulating one directory per copy that
/// ever existed.
pub fn discard(data_dir: &Path, container_id: &str) {
    // The generated configuration, and a backup fetched from somewhere
    // else. The second is not generated but it is not data either: it is
    // a copy of somebody's bucket, kept only until the unpack, and the
    // original is still in the bucket. Left behind it would be the
    // largest directory on the disk with nothing claiming it.
    for path in [
        data_dir.join("config").join(container_id),
        fetched_dir(data_dir, container_id),
    ] {
        if let Err(error) = std::fs::remove_dir_all(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(directory = %path.display(), %error, "removing what a copy left");
            }
        }
    }
}

/// Where a backup fetched from a destination waits to be unpacked.
///
/// Keyed on the container id of the copy being restored — the *new* one —
/// like every other directory this module owns, so `ls` reads the same on
/// both sides and `discard` can find it without being told.
pub fn fetched_dir(data_dir: &Path, container_id: &str) -> PathBuf {
    data_dir.join("fetched").join(container_id)
}

/// Where a primary's finished write-ahead log is kept.
///
/// Beside the volumes rather than inside one, because it has to outlive
/// the data directory: a restore reads the archive *while* replacing
/// what the archive came from, and a log kept inside the volume would be
/// deleted by the thing that needs it.
///
/// **Keyed on the service id, and not the container id like everything
/// else here.** Everything else goes when its database goes; this is
/// the one directory meant to outlive what wrote it, so it is the one a
/// name can outlive too. It was the container id, and a database deleted
/// and made again under the same name inherited its predecessor's
/// archive: owned by the old image's user, holding a
/// `000000010000000000000001.gz` the new one would also write. The
/// archive command refuses to overwrite a segment, so every segment was
/// refused, Postgres kept them all, and node-0's disk filled in twelve
/// hours (2026-11-02) with nothing on any page.
pub fn archive_dir(data_dir: &Path, service_id: &str) -> PathBuf {
    data_dir.join("wal").join(service_id)
}

/// Take over an archive written under the container id, from before
/// archives were keyed on the service.
///
/// A rename, which a running server does not notice: its bind mount
/// holds the directory and not the name, so it goes on archiving into
/// the same place now that the place is called something else.
///
/// **Not when the archive predates the database.** A segment archived
/// before the row existed was archived by a database that no longer
/// does — the case that made this necessary — and adopting it would
/// carry the fault through the upgrade. That directory stays where it
/// is, and `leftovers` names it.
pub fn adopt_archive(
    data_dir: &Path,
    container_id: &str,
    service_id: &str,
    created_at: i64,
) -> bool {
    let legacy = data_dir.join("wal").join(container_id);
    let adopted = archive_dir(data_dir, service_id);
    if !legacy.is_dir() || adopted.exists() || older_than(&legacy, created_at) {
        return false;
    }
    match std::fs::rename(&legacy, &adopted) {
        Ok(()) => {
            tracing::info!(from = %legacy.display(), to = %adopted.display(), "archive adopted");
            true
        }
        Err(error) => {
            tracing::warn!(directory = %legacy.display(), %error, "could not adopt an archive");
            false
        }
    }
}

fn older_than(directory: &Path, at: i64) -> bool {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.metadata().ok()?.modified().ok())
        .filter_map(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .any(|since| (since.as_millis() as i64) < at)
}

/// What this copy's server has finished and not archived.
///
/// Nothing for a copy whose data directory is on another node: the
/// directory is not here to read.
pub fn waiting_to_archive(
    data_dir: &Path,
    container_id: &str,
) -> crate::infra::repositories::wal_archive::Waiting {
    crate::infra::repositories::wal_archive::waiting(
        &crate::infra::repositories::volumes::directory(data_dir, container_id, postgres::VOLUME)
            .join("pgdata"),
    )
}

/// Throw away a deleted database's archive.
///
/// Its volume has already gone, and nothing restores from an archive
/// alone: a restore is made from a database's own page, which is gone
/// with it, and a node restore never reads one.
pub fn discard_archive(data_dir: &Path, service_id: &str) {
    let path = archive_dir(data_dir, service_id);
    match std::fs::remove_dir_all(&path) {
        Ok(()) => tracing::info!(directory = %path.display(), "discarded an archive"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => tracing::warn!(directory = %path.display(), %error, "discarding an archive"),
    }
}

/// Where this copy reads the files the node writes for it.
///
/// `pub(crate)` because the node's certificate authority goes in here too,
/// for **every** container and not only a database's: one destination, so a
/// managed engine gets it through the mount it already has rather than a
/// second bind on the same path.
pub(crate) fn config_dir(data_dir: &Path, container_id: &str) -> PathBuf {
    data_dir.join("config").join(container_id).join("conf")
}

fn init_dir(data_dir: &Path, container_id: &str) -> PathBuf {
    data_dir.join("config").join(container_id).join("initdb")
}

/// The slot a container id ends in.
///
/// `Replica::container_id` puts it there and leaves it off slot 1, so
/// the absence of a numeric last component *is* slot 1. Read back
/// rather than threaded through: the id is the one thing every layer
/// here already agrees about.
fn slot_of(container_id: &str) -> u32 {
    container_id
        .rsplit('.')
        .next()
        .and_then(|last| last.parse().ok())
        .unwrap_or(1)
}

pub async fn qualified_name(
    database: &wabot::sqlite::SqliteDatabase,
    service: &crate::domain::entities::service::Service,
    project_slug: &str,
    suffix: Option<&str>,
) -> crate::domain::errors::PlatformResult<Option<String>> {
    if let Some(chosen) = crate::infra::repositories::ports::of_service(database, &service.id)
        .await?
        .into_iter()
        .find_map(|port| port.hostname)
    {
        return Ok(Some(chosen));
    }
    if let Some(told) = crate::infra::repositories::databases::of_service(database, &service.id)
        .await?
        .and_then(|row| row.owner_name)
    {
        return Ok(Some(told));
    }
    Ok(suffix.map(|domain| format!("{}.{project_slug}.{domain}", service.slug)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::entities::database::Engine;

    fn archived_at(directory: &Path, name: &str, at: i64) {
        std::fs::create_dir_all(directory).expect("mkdir");
        let file = std::fs::File::create(directory.join(name)).expect("create");
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_millis(at as u64))
            .expect("set the time");
    }

    #[test]
    fn an_archive_named_after_its_container_moves_to_its_service() {
        let dir = tempfile::tempdir().expect("tempdir");
        let legacy = dir.path().join("wal").join("shop.orders");
        archived_at(&legacy, "000000010000000000000001.gz", 2_000_000);

        assert!(adopt_archive(
            dir.path(),
            "shop.orders",
            "svc-orders",
            1_000_000
        ));

        assert!(!legacy.exists());
        assert!(archive_dir(dir.path(), "svc-orders")
            .join("000000010000000000000001.gz")
            .exists());
    }

    /// What node-0 had on 2026-11-02: a database deleted on the 1st and
    /// made again under its name, and the first one's archive still
    /// there, holding a segment the new one would also write. Adopting it
    /// would carry the fault through the upgrade.
    #[test]
    fn an_archive_older_than_its_database_is_not_adopted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let legacy = dir.path().join("wal").join("shop.orders");
        archived_at(&legacy, "000000010000000000000001.gz", 1_000_000);
        archived_at(&legacy, "000000010000000000000002.gz", 3_000_000);

        assert!(!adopt_archive(
            dir.path(),
            "shop.orders",
            "svc-orders",
            2_000_000
        ));

        assert!(legacy.join("000000010000000000000001.gz").exists());
        assert!(!archive_dir(dir.path(), "svc-orders").exists());
    }

    #[test]
    fn an_archive_is_not_adopted_over_one_the_service_already_has() {
        let dir = tempfile::tempdir().expect("tempdir");
        archived_at(
            &dir.path().join("wal").join("shop.orders"),
            "000000010000000000000001.gz",
            2_000_000,
        );
        archived_at(
            &archive_dir(dir.path(), "svc-orders"),
            "000000010000000000000009.gz",
            2_000_000,
        );

        assert!(!adopt_archive(
            dir.path(),
            "shop.orders",
            "svc-orders",
            1_000_000
        ));
        assert!(!archive_dir(dir.path(), "svc-orders")
            .join("000000010000000000000001.gz")
            .exists());
    }

    #[test]
    fn two_databases_with_one_name_have_two_archives() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_ne!(
            archive_dir(dir.path(), "svc-first"),
            archive_dir(dir.path(), "svc-second")
        );
    }

    fn database() -> Database {
        Database {
            service_id: "svc-1".into(),
            engine: Engine::Postgres,
            mode: crate::domain::entities::database::Mode::Store,
            version: "17".into(),
            admin_user: "orders".into(),
            admin_password: "secret".into(),
            database_name: "orders".into(),
            replication_user: "wabot_replication".into(),
            replication_password: "also-secret".into(),
            primary_slot: 1,
            primary_endpoint: None,
            owner_domain: None,
            restored_from: None,
            recovery_target: None,
            replication_from: None,
            owner_name: None,
            owner_published: false,
        }
    }

    fn plan<'a>(
        data_dir: &'a Path,
        container_id: &'a str,
        row: &'a Database,
        role: postgres::Role,
    ) -> Plan<'a> {
        Plan {
            archiving: false,
            restoring: None,
            data_dir,
            container_id,
            database: row,
            role,
            memory_limit: Some(128 * 1024 * 1024),
            subnet: "10.42.3.0/24".into(),
            replication_from: Vec::new(),
            published: false,
            primary: None,
        }
    }

    #[test]
    fn a_primary_gets_its_credentials_and_its_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = database();
        let prepared =
            prepare(&plan(dir.path(), "demo.db", &row, postgres::Role::Primary)).expect("prepared");

        let env: std::collections::BTreeMap<_, _> = prepared.env.into_iter().collect();
        assert_eq!(env.get("POSTGRES_USER").map(String::as_str), Some("orders"));
        assert_eq!(
            env.get("PGDATA").map(String::as_str),
            Some(postgres::PGDATA)
        );

        let conf = config_dir(dir.path(), "demo.db").join("pg_hba.conf");
        assert!(conf.exists());
        assert!(std::fs::read_to_string(&conf)
            .expect("read")
            .contains("10.42.3.0/24"));

        let script = init_dir(dir.path(), "demo.db").join("010-wabot-replication.sql");
        assert!(std::fs::read_to_string(script)
            .expect("read")
            .contains("wabot_replication"));

        assert_eq!(prepared.mounts.len(), 2);
        assert!(prepared.mounts.iter().all(|mount| mount.read_only));
        assert_eq!(prepared.shm_size, Some(32 * 1024 * 1024));
    }

    #[test]
    fn a_mysql_primary_gets_its_tuning_its_users_and_no_restore() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = Database {
            engine: Engine::Mysql,
            version: "8.4".into(),
            ..database()
        };
        let mut plan = plan(dir.path(), "demo.db", &row, postgres::Role::Primary);
        plan.memory_limit = Some(256 * 1024 * 1024);
        let prepared = prepare(&plan).expect("prepared");

        assert!(prepared
            .args
            .contains(&"--innodb-buffer-pool-size=48M".to_string()));
        assert_eq!(prepared.max_connections, 20);
        let env: std::collections::BTreeMap<_, _> = prepared.env.into_iter().collect();
        assert_eq!(env.get("MYSQL_USER").map(String::as_str), Some("orders"));
        assert!(!env.contains_key("PGDATA"));

        let init = init_dir(dir.path(), "demo.db");
        assert!(std::fs::read_to_string(init.join("010-wabot-node.sql"))
            .expect("read")
            .contains("wabot_replication"));
        assert!(!init.join("020-wabot-restore.sh").exists());
        assert!(
            !config_dir(dir.path(), "demo.db")
                .join("pg_hba.conf")
                .exists(),
            "MySQL has no use for Postgres's access file"
        );
        assert!(prepared
            .mounts
            .iter()
            .all(|mount| mount.destination != mysql::BASE_MOUNT));
    }

    /// The entrypoint initialises only an empty directory, so one left
    /// initialised by a load that failed would start as it was: a
    /// database holding part of a backup, answering as if it were all of
    /// it.
    #[test]
    fn a_mysql_restore_that_stopped_part_way_is_loaded_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = Database {
            engine: Engine::Mysql,
            version: "8.4".into(),
            restored_from: Some("/backups/1/volumes/demo.db".into()),
            ..database()
        };
        let data = mysql_data(dir.path(), "demo.db");
        std::fs::create_dir_all(data.join("mysql")).expect("half a load");

        let mut plan = plan(dir.path(), "demo.db", &row, postgres::Role::Restoring);
        plan.restoring = Some(Restoring {
            base: "/backups/1/volumes/demo.db".into(),
            archive: dir.path().join("wal"),
            target: None,
        });
        let prepared = prepare(&plan).expect("prepared");

        assert!(!data.exists(), "the half-loaded directory is thrown away");
        assert!(init_dir(dir.path(), "demo.db")
            .join("020-wabot-restore.sh")
            .exists());
        assert!(prepared.mounts.iter().any(|mount| {
            mount.destination == mysql::BASE_MOUNT
                && mount.read_only
                && mount.source == std::path::Path::new("/backups/1/volumes/demo.db")
        }));
        assert!(
            prepared.restoring.is_none(),
            "nothing is unpacked before the server starts"
        );

        std::fs::create_dir_all(data.join("mysql")).expect("a finished load");
        std::fs::write(data.join(mysql::RESTORED_MARK), "").expect("mark");
        assert!(mysql_restored(dir.path(), "demo.db"));
        plan.restoring = None;
        prepare(&plan).expect("prepared again");
        assert!(data.join("mysql").exists(), "a finished restore is kept");
        assert!(!init_dir(dir.path(), "demo.db")
            .join("020-wabot-restore.sh")
            .exists());
    }

    /// A standby's data directory arrives seeded, so the entrypoint
    /// finds `PG_VERSION` and never runs `initdb` — handing it
    /// `POSTGRES_PASSWORD` would describe an initialisation that is not
    /// going to happen.
    #[test]
    fn a_standby_is_told_where_to_follow_and_not_how_to_initialise() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = database();
        let mut plan = plan(dir.path(), "demo.db.2", &row, postgres::Role::Standby);
        plan.primary = Some(("10.42.0.1".into(), 30000));

        let prepared = prepare(&plan).expect("prepared");
        let env: std::collections::BTreeMap<_, _> = prepared.env.iter().cloned().collect();
        assert!(!env.contains_key("POSTGRES_PASSWORD"));
        assert_eq!(
            env.get("PGDATA").map(String::as_str),
            Some(postgres::PGDATA)
        );

        let arguments = prepared.args.join(" ");
        // The conninfo is built here, from the pair, so the server and
        // `pg_basebackup` cannot be told two different things.
        assert!(
            arguments.contains("primary_conninfo=host=10.42.0.1 port=30000"),
            "{arguments}"
        );
        assert!(arguments.contains("user=wabot_replication"), "{arguments}");
        // And the same pair comes back out for the seed to dial.
        assert_eq!(
            prepared.primary_endpoint,
            Some(("10.42.0.1".to_string(), 30000))
        );
        assert!(
            arguments.contains("primary_slot_name=wabot_slot_2"),
            "{arguments}"
        );
        assert!(arguments.contains("hot_standby=on"), "{arguments}");
    }

    /// A standby cannot be started below what its own log records.
    ///
    /// Postgres refuses recovery when `max_connections` is lower than
    /// the primary's value *in the log still to be replayed*, not the
    /// primary's value now — so lowering a database's memory took the
    /// primary down a rung happily and left the standby aborting
    /// recovery for ever, which is what Jorge found on the node with a
    /// 256 MB database moved to 64 MB.
    ///
    /// The number comes from the same `prepare` that writes the
    /// arguments, so the thing compared and the thing passed cannot
    /// differ.
    #[test]
    fn a_standby_whose_ceiling_came_down_has_to_be_copied_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = database();
        let id = "demo.db.2";

        let mut big = plan(dir.path(), id, &row, postgres::Role::Standby);
        big.memory_limit = Some(256 * 1024 * 1024);
        big.primary = Some(("10.42.0.1".into(), 30000));
        let big = prepare(&big).expect("prepared");
        assert_eq!(big.max_connections, 40);

        // Nothing recorded yet: a volume seeded before any of this
        // existed is left alone rather than copied again on sight.
        assert!(!outgrown(dir.path(), id, big.max_connections));
        crate::infra::repositories::volumes::ensure(dir.path(), id, postgres::VOLUME)
            .expect("volume");
        record_ceiling(dir.path(), id, big.max_connections);

        let mut small = plan(dir.path(), id, &row, postgres::Role::Standby);
        small.memory_limit = Some(64 * 1024 * 1024);
        small.primary = Some(("10.42.0.1".into(), 30000));
        let small = prepare(&small).expect("prepared");
        assert_eq!(small.max_connections, 10);

        assert!(
            outgrown(dir.path(), id, small.max_connections),
            "the log records 40 and this would start at 10"
        );
        // The other direction is fine, and must not cost a copy: a
        // standby may run above the primary, never below it.
        assert!(!outgrown(dir.path(), id, big.max_connections));
        record_ceiling(dir.path(), id, small.max_connections);
        assert!(!outgrown(dir.path(), id, small.max_connections));

        // And what it throws away is the data directory alone — the
        // volume around it holds the certificate the server reads.
        let volume =
            crate::infra::repositories::volumes::directory(dir.path(), id, postgres::VOLUME);
        std::fs::create_dir_all(volume.join("pgdata")).expect("pgdata");
        std::fs::write(volume.join("pgdata").join(postgres::VERSION_FILE), "17").expect("write");
        std::fs::create_dir_all(tls_dir(dir.path(), id)).expect("tls");
        discard_standby_data(dir.path(), id).expect("discarded");
        assert!(!seeded(dir.path(), id), "the next deployment seeds it");
        assert!(tls_dir(dir.path(), id).exists(), "and the rest stays");
    }

    /// The slot is read back off the container id, which is the one
    /// thing every layer here already agrees about — and slot 1 is the
    /// one with no suffix.
    #[test]
    fn the_slot_comes_back_off_the_container_id() {
        assert_eq!(slot_of("demo.db"), 1);
        assert_eq!(slot_of("demo.db.2"), 2);
        assert_eq!(slot_of("demo.db.17"), 17);
        assert_eq!(slot_of("demo.api"), 1, "a name is not a slot");
    }

    /// Rebuilt from the rows every time: a file written when the
    /// database was created would not know about a standby added this
    /// morning.
    #[test]
    fn the_hba_is_rewritten_with_whatever_the_rows_say_now() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = database();
        prepare(&plan(dir.path(), "demo.db", &row, postgres::Role::Primary)).expect("first");

        let mut second = plan(dir.path(), "demo.db", &row, postgres::Role::Primary);
        second.replication_from = vec!["10.42.0.7/32".into()];
        prepare(&second).expect("second");

        let conf = std::fs::read_to_string(config_dir(dir.path(), "demo.db").join("pg_hba.conf"))
            .expect("read");
        assert!(conf.contains("10.42.0.7/32"), "{conf}");
    }

    #[test]
    fn discarding_what_is_not_there_is_quiet() {
        let dir = tempfile::tempdir().expect("tempdir");
        discard(dir.path(), "demo.db");

        let row = database();
        prepare(&plan(dir.path(), "demo.db", &row, postgres::Role::Primary)).expect("prepared");
        discard(dir.path(), "demo.db");
        assert!(!config_dir(dir.path(), "demo.db").exists());
    }

    fn valkey(mode: crate::domain::entities::database::Mode) -> Database {
        Database {
            engine: Engine::Valkey,
            version: "9.1".into(),
            mode,
            ..database()
        }
    }

    #[test]
    fn a_valkey_server_reads_its_settings_and_users_from_files_the_node_wrote() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = valkey(crate::domain::entities::database::Mode::Store);
        let prepared =
            prepare(&plan(dir.path(), "demo.db", &row, postgres::Role::Primary)).expect("prepared");

        assert_eq!(prepared.args, vec!["/etc/wabot/valkey.conf".to_string()]);
        assert!(prepared.env.is_empty(), "nothing secret in the environment");
        let conf = config_dir(dir.path(), "demo.db");
        let users = std::fs::read_to_string(conf.join(valkey::ACL_FILE)).expect("users");
        assert!(users.contains("user orders on #"), "{users}");
        assert!(!users.contains("secret"), "{users}");
        assert!(prepared.mounts.iter().any(|mount| {
            mount.destination == "/etc/wabot" && mount.read_only && mount.source == conf
        }));
        assert_eq!(
            prepared.memory_high,
            Some(valkey::memory_high(128 * 1024 * 1024))
        );
    }

    /// A cache has no volume row, so nothing else would mount the directory
    /// its certificate is written into, and a server told to read
    /// `/data/tls/server.key` would not start.
    #[test]
    fn a_cache_is_given_the_directory_its_certificate_is_in_and_a_store_is_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let at_data = |mode| {
            let row = valkey(mode);
            prepare(&plan(dir.path(), "demo.db", &row, postgres::Role::Primary))
                .expect("prepared")
                .mounts
                .iter()
                .any(|mount| mount.destination == valkey::DATA_MOUNT)
        };
        assert!(at_data(crate::domain::entities::database::Mode::Cache));
        assert!(
            !at_data(crate::domain::entities::database::Mode::Store),
            "a store's volume row mounts it already"
        );
    }

    #[test]
    fn a_restored_valkey_starts_from_the_backup_once_and_never_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backup = dir.path().join("backups/1/volumes/shop.cache");
        std::fs::create_dir_all(&backup).expect("backup dir");
        std::fs::write(backup.join(valkey::DUMP_FILE), b"REDIS0011first").expect("dump");
        let row = Database {
            restored_from: Some(backup.display().to_string()),
            ..valkey(crate::domain::entities::database::Mode::Store)
        };
        let mut plan = plan(dir.path(), "demo.db", &row, postgres::Role::Restoring);
        plan.restoring = Some(Restoring {
            base: backup.clone(),
            archive: dir.path().join("wal"),
            target: None,
        });
        prepare(&plan).expect("prepared");

        let aof = valkey_volume(dir.path(), "demo.db").join(valkey::AOF_DIR);
        assert_eq!(
            std::fs::read(aof.join(valkey::AOF_BASE)).expect("base"),
            b"REDIS0011first"
        );
        assert_eq!(
            std::fs::read_to_string(aof.join(valkey::AOF_MANIFEST)).expect("manifest"),
            valkey::manifest()
        );
        assert!(valkey_restored(dir.path(), "demo.db"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |path: &Path| std::fs::metadata(path).expect("there").permissions().mode() & 0o777;
            assert_eq!(mode(&aof), 0o700, "nobody else on the machine lists it");
            assert_eq!(mode(&aof.join(valkey::AOF_BASE)), 0o600, "nor reads it");
        }

        std::fs::write(aof.join("appendonly.aof.1.incr.aof"), b"written since").expect("writes");
        std::fs::write(backup.join(valkey::DUMP_FILE), b"REDIS0011second").expect("newer");
        prepare(&plan).expect("prepared again");
        assert!(
            aof.join("appendonly.aof.1.incr.aof").exists(),
            "what was written after the restore is kept"
        );
        assert_eq!(
            std::fs::read(aof.join(valkey::AOF_BASE)).expect("base"),
            b"REDIS0011first"
        );
    }

    /// A backup taken while a database was not running holds its files and
    /// no dump, so a restore that knew only the dump would have refused a
    /// backup that holds it.
    #[test]
    fn a_valkey_restored_from_files_at_rest_starts_on_its_whole_aof() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backup = dir.path().join("backups/1/volumes/shop.cache");
        let resting = backup.join(postgres::VOLUME).join(valkey::AOF_DIR);
        std::fs::create_dir_all(&resting).expect("its aof");
        std::fs::write(resting.join(valkey::AOF_BASE), b"REDIS0011base").expect("base");
        std::fs::write(resting.join("appendonly.aof.1.incr.aof"), b"appended").expect("incr");
        std::fs::write(resting.join(valkey::AOF_MANIFEST), "the original's").expect("manifest");
        let row = Database {
            restored_from: Some(backup.display().to_string()),
            ..valkey(crate::domain::entities::database::Mode::Store)
        };
        let mut plan = plan(dir.path(), "demo.db", &row, postgres::Role::Restoring);
        plan.restoring = Some(Restoring {
            base: backup.clone(),
            archive: dir.path().join("wal"),
            target: None,
        });
        prepare(&plan).expect("prepared");

        let aof = valkey_volume(dir.path(), "demo.db").join(valkey::AOF_DIR);
        assert_eq!(
            std::fs::read(aof.join(valkey::AOF_BASE)).expect("base"),
            b"REDIS0011base"
        );
        assert_eq!(
            std::fs::read(aof.join("appendonly.aof.1.incr.aof")).expect("incr"),
            b"appended",
            "what was written after the base is the newest of what it held"
        );
        assert_eq!(
            std::fs::read_to_string(aof.join(valkey::AOF_MANIFEST)).expect("manifest"),
            "the original's",
            "the manifest that names both files, not one naming the base alone"
        );
        assert!(valkey_restored(dir.path(), "demo.db"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode =
                |path: &Path| std::fs::metadata(path).expect("there").permissions().mode() & 0o777;
            assert_eq!(mode(&aof), 0o700);
            assert_eq!(mode(&aof.join("appendonly.aof.1.incr.aof")), 0o600);
        }

        std::fs::write(aof.join("appendonly.aof.2.incr.aof"), b"written since").expect("writes");
        prepare(&plan).expect("prepared again");
        assert!(
            aof.join("appendonly.aof.2.incr.aof").exists(),
            "what was written after the restore is kept"
        );
    }

    /// The same, for the engine whose restore is a dump its entrypoint
    /// loads: a data directory is put in place before the server starts,
    /// and nothing is left telling the entrypoint to load a dump that the
    /// backup does not hold.
    #[test]
    fn a_mysql_restored_from_files_at_rest_is_in_place_before_it_starts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backup = dir.path().join("backups/1/volumes/shop.orders");
        let resting = backup.join(postgres::VOLUME).join(mysql::DATA_DIR);
        std::fs::create_dir_all(resting.join("mysql")).expect("its system schema");
        std::fs::create_dir_all(resting.join("orders")).expect("its own");
        std::fs::write(resting.join("orders").join("lines.ibd"), b"rows").expect("a table");
        std::fs::write(resting.join("ibdata1"), b"system").expect("the system tablespace");
        let row = Database {
            engine: Engine::Mysql,
            version: "8.4".into(),
            restored_from: Some(backup.display().to_string()),
            ..database()
        };
        let init = init_dir(dir.path(), "demo.db");
        std::fs::create_dir_all(&init).expect("init");
        std::fs::write(init.join("020-wabot-restore.sh"), "an earlier try").expect("script");
        let data = mysql_data(dir.path(), "demo.db");
        std::fs::create_dir_all(data.join("mysql")).expect("half of an earlier try");
        std::fs::write(data.join("stale"), b"stale").expect("stale");

        let mut plan = plan(dir.path(), "demo.db", &row, postgres::Role::Restoring);
        plan.restoring = Some(Restoring {
            base: backup.clone(),
            archive: dir.path().join("wal"),
            target: None,
        });
        let prepared = prepare(&plan).expect("prepared");

        assert_eq!(
            std::fs::read(data.join("orders").join("lines.ibd")).expect("the table"),
            b"rows"
        );
        assert_eq!(
            std::fs::read(data.join("ibdata1")).expect("system"),
            b"system"
        );
        assert!(!data.join("stale").exists(), "nothing of the earlier try");
        assert!(mysql_restored(dir.path(), "demo.db"));
        assert!(!init.join("020-wabot-restore.sh").exists());
        assert!(prepared
            .mounts
            .iter()
            .all(|mount| mount.destination != mysql::BASE_MOUNT));
        assert!(
            !data.with_extension("new").exists(),
            "nothing is left beside it"
        );
    }

    /// One spelling for two readers: what a backup looks for to know it
    /// holds a database at rest, and what each engine's own start reads.
    /// Apart, a copy would be taken that no restore finds.
    #[test]
    fn what_marks_files_at_rest_is_what_each_engine_reads_to_start() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = crate::infra::repositories::volumes::root(dir.path());
        for (engine, container) in [
            (Engine::Postgres, "shop.pg"),
            (Engine::Mysql, "shop.my"),
            (Engine::Valkey, "shop.vk"),
        ] {
            assert!(!holds_data(engine, dir.path(), container));
            let mark = root.join(container).join(engine.resting_file());
            match engine {
                Engine::Mysql => std::fs::create_dir_all(&mark).expect("a schema"),
                _ => {
                    std::fs::create_dir_all(mark.parent().expect("a parent")).expect("dirs");
                    std::fs::write(&mark, "").expect("a file");
                }
            }
            assert!(holds_data(engine, dir.path(), container));
        }
        assert!(seeded(dir.path(), "shop.pg"));
        assert!(mysql_initialised(dir.path(), "shop.my"));
        assert!(valkey_restored(dir.path(), "shop.vk"));
    }

    #[test]
    fn files_at_rest_are_copied_as_they_lie_and_nothing_is_copied_of_what_holds_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let into = dir.path().join("backup/volumes/shop.pg");
        assert_eq!(
            copy_at_rest(Engine::Postgres, dir.path(), "shop.pg", &into).expect("asked"),
            None
        );
        assert!(
            !into.exists(),
            "a backup claims no copy of what held nothing"
        );

        let volume = crate::infra::repositories::volumes::root(dir.path()).join("shop.pg");
        let pgdata = volume.join(postgres::VOLUME).join(postgres::PGDATA_DIR);
        std::fs::create_dir_all(pgdata.join("base/5")).expect("a database");
        std::fs::create_dir_all(pgdata.join("pg_notify")).expect("an empty directory");
        std::fs::write(pgdata.join(postgres::VERSION_FILE), "17").expect("version");
        std::fs::write(pgdata.join("base/5/1259"), b"pages").expect("a relation");

        let bytes = copy_at_rest(Engine::Postgres, dir.path(), "shop.pg", &into)
            .expect("copied")
            .expect("it holds one");
        assert_eq!(bytes, 7);
        let copy = into.join(postgres::VOLUME).join(postgres::PGDATA_DIR);
        assert_eq!(
            std::fs::read(copy.join("base/5/1259")).expect("there"),
            b"pages"
        );
        assert!(
            copy.join("pg_notify").is_dir(),
            "Postgres does not start without its empty directories"
        );
        assert!(into.join(Engine::Postgres.resting_file()).exists());
    }

    #[test]
    fn an_imported_dump_replaces_the_aof_at_the_next_deployment_and_is_consumed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let row = valkey(crate::domain::entities::database::Mode::Store);
        let volume = valkey_volume(dir.path(), "demo.db");
        std::fs::create_dir_all(volume.join(valkey::AOF_DIR)).expect("an aof");
        std::fs::write(volume.join(valkey::AOF_DIR).join("old.incr.aof"), b"old").expect("old");
        std::fs::write(volume.join(valkey::DUMP_FILE), b"REDIS0011stale").expect("stale");
        let source = dir.path().join("upload.rdb");
        std::fs::write(&source, b"REDIS0011imported").expect("upload");

        place_valkey_import(dir.path(), "demo.db", &source).expect("placed");
        assert!(volume.join(valkey::PENDING_IMPORT).exists());
        prepare(&plan(dir.path(), "demo.db", &row, postgres::Role::Primary)).expect("prepared");

        let aof = volume.join(valkey::AOF_DIR);
        assert_eq!(
            std::fs::read(aof.join(valkey::AOF_BASE)).expect("base"),
            b"REDIS0011imported"
        );
        assert!(!aof.join("old.incr.aof").exists(), "the old AOF is gone");
        assert!(
            !volume.join(valkey::DUMP_FILE).exists(),
            "and so is a dump Valkey would otherwise prefer to nothing"
        );
        assert!(!volume.join(valkey::PENDING_IMPORT).exists(), "consumed");
        assert!(!volume.join(format!("{}.new", valkey::AOF_DIR)).exists());
    }
}
