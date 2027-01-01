//! A managed database: an engine, a version, and the credentials the
//! node minted for it.
//!
//! **A name belongs to the database, not to the machine holding a copy.**
//! `owner_domain` is why: the long name used to be built from the local
//! node's domain, so the same database answered to a different qualified
//! name on each machine and its certificate matched neither.

use serde::Serialize;

use crate::domain::entities::service::Kind;
use crate::domain::policies::{mysql, postgres, valkey};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    Postgres,
    Mysql,
    Valkey,
    /// A row written by a newer node. Held and refused, never parsed
    /// into a panic.
    Unknown,
}

// `Unknown` answers with Postgres's facts below because the deploy path
// refuses it before anything is started, and Postgres is what every row
// before a second engine was.
impl Engine {
    pub const OFFERED: [Engine; 3] = [Engine::Postgres, Engine::Mysql, Engine::Valkey];

    pub fn as_str(self) -> &'static str {
        match self {
            Engine::Postgres => "postgres",
            Engine::Mysql => "mysql",
            Engine::Valkey => "valkey",
            Engine::Unknown => "unknown",
        }
    }

    /// What the console calls it. Not translated — it is a product
    /// name.
    pub fn label(self) -> &'static str {
        match self {
            Engine::Postgres => "PostgreSQL",
            Engine::Mysql => "MySQL",
            Engine::Valkey => "Valkey",
            Engine::Unknown => "unknown",
        }
    }

    pub fn parse(text: &str) -> Self {
        match text {
            "postgres" => Engine::Postgres,
            "mysql" => Engine::Mysql,
            "valkey" => Engine::Valkey,
            _ => Engine::Unknown,
        }
    }

    pub fn kind(self) -> Kind {
        match self {
            Engine::Postgres => Kind::Postgres,
            Engine::Mysql => Kind::Mysql,
            Engine::Valkey => Kind::Valkey,
            Engine::Unknown => Kind::Unknown,
        }
    }

    pub fn image_for(self, version: &str) -> String {
        match self {
            Engine::Mysql => mysql::image_for(version),
            Engine::Valkey => valkey::image_for(version),
            Engine::Postgres | Engine::Unknown => postgres::image_for(version),
        }
    }

    pub fn versions(self) -> &'static [&'static str] {
        match self {
            Engine::Mysql => &mysql::VERSIONS,
            Engine::Valkey => &valkey::VERSIONS,
            Engine::Postgres | Engine::Unknown => &postgres::VERSIONS,
        }
    }

    pub fn default_version(self) -> &'static str {
        match self {
            Engine::Mysql => mysql::DEFAULT_VERSION,
            Engine::Valkey => valkey::DEFAULT_VERSION,
            Engine::Postgres | Engine::Unknown => postgres::DEFAULT_VERSION,
        }
    }

    /// The version an image says it runs, when that is not the one this
    /// database was made as.
    ///
    /// Asked because nothing else would notice: PostgreSQL 16 under a row
    /// that says 17 initialises, starts and answers, and from then on the
    /// page, a restore and every upgrade reason about the wrong engine. An
    /// image that declares nothing is let through — it is somebody's own,
    /// and the form already said a custom image is theirs to answer for.
    pub fn other_version_in(self, image_env: &[String], version: &str) -> Option<String> {
        let variable = format!(
            "{}=",
            match self {
                Engine::Mysql => mysql::MAJOR_VARIABLE,
                Engine::Valkey => valkey::VERSION_VARIABLE,
                Engine::Postgres | Engine::Unknown => postgres::MAJOR_VARIABLE,
            }
        );
        image_env
            .iter()
            .find_map(|line| line.strip_prefix(variable.as_str()))
            .filter(|declared| {
                *declared != version && !declared.starts_with(&format!("{version}."))
            })
            .map(str::to_string)
    }

    /// Another engine's image, named by what it declares: a Redis image under
    /// a Valkey row carries neither the tools the node runs against it nor a
    /// licence this node offers to tenants.
    pub fn other_engine_in(self, image_env: &[String]) -> Option<&'static str> {
        let declares = |variable: &str| {
            image_env
                .iter()
                .any(|line| line.starts_with(&format!("{variable}=")))
        };
        match self {
            Engine::Valkey
                if declares(valkey::REDIS_VARIABLE) && !declares(valkey::VERSION_VARIABLE) =>
            {
                Some("Redis")
            }
            _ => None,
        }
    }

    /// The smallest ceiling a database of this engine is given — made,
    /// resized or restored. One number everywhere, decided 2026-11-12: a
    /// Postgres already initialised runs in 64 MB, but settings that
    /// offered it while the new-database form did not read as a size the
    /// form had lost.
    pub fn floor(self) -> u64 {
        match self {
            Engine::Mysql => mysql::FLOOR,
            Engine::Valkey => valkey::FLOOR,
            Engine::Postgres | Engine::Unknown => postgres::INITDB_FLOOR,
        }
    }

    pub fn port(self) -> u16 {
        match self {
            Engine::Mysql => mysql::PORT,
            Engine::Valkey => valkey::PORT,
            Engine::Postgres | Engine::Unknown => postgres::PORT,
        }
    }

    pub fn data_mount(self) -> &'static str {
        match self {
            Engine::Mysql => mysql::DATA_MOUNT,
            Engine::Valkey => valkey::DATA_MOUNT,
            Engine::Postgres | Engine::Unknown => postgres::DATA_MOUNT,
        }
    }

    pub fn tls_dir(self) -> &'static str {
        match self {
            Engine::Mysql => mysql::TLS_DIR,
            Engine::Valkey => valkey::TLS_DIR,
            Engine::Postgres | Engine::Unknown => postgres::TLS_DIR,
        }
    }

    /// Who the server runs as, by name, so the image resolves the number.
    pub fn server_user(self) -> &'static str {
        match self {
            Engine::Mysql => mysql::SERVER_USER,
            Engine::Valkey => valkey::SERVER_USER,
            Engine::Postgres | Engine::Unknown => "postgres",
        }
    }

    /// The file a backup of this engine leaves in its volume's directory,
    /// which is how a restore knows a backup holds one.
    pub fn backup_file(self) -> &'static str {
        match self {
            Engine::Mysql => mysql::DUMP_FILE,
            Engine::Valkey => valkey::DUMP_FILE,
            Engine::Postgres | Engine::Unknown => postgres::BASE_FILE,
        }
    }

    /// What a backup holds of one that was not running, under the
    /// directory named for its container: its files as they lay, since
    /// nothing was answering to write [`Engine::backup_file`]. The path is
    /// the one each engine's own start reads to know it holds a database.
    pub fn resting_file(self) -> String {
        match self {
            Engine::Mysql => format!("{}/{}", postgres::VOLUME, mysql::INITIALISED),
            Engine::Valkey => format!(
                "{}/{}/{}",
                postgres::VOLUME,
                valkey::AOF_DIR,
                valkey::AOF_MANIFEST
            ),
            Engine::Postgres | Engine::Unknown => format!(
                "{}/{}/{}",
                postgres::VOLUME,
                postgres::PGDATA_DIR,
                postgres::VERSION_FILE
            ),
        }
    }

    pub fn backup_files(self) -> [String; 2] {
        [self.backup_file().to_string(), self.resting_file()]
    }

    /// Whether a second copy, read-only, is something this engine has.
    pub fn has_standbys(self) -> bool {
        matches!(self, Engine::Postgres)
    }

    pub fn identifier(self, slug: &str, node_user: &str) -> String {
        match self {
            Engine::Mysql => mysql::identifier(&identifier(slug), node_user),
            Engine::Valkey => valkey::identifier(&identifier(slug), node_user),
            Engine::Postgres | Engine::Unknown => identifier(slug),
        }
    }
}

/// What a database keeps when its container stops: everything, or nothing.
///
/// Chosen when it is made and never changed, because one direction deletes
/// data: Valkey loads any `dump.rdb` it finds whatever its settings say, so a
/// store turned into a cache would have to have its disk emptied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Store,
    Cache,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Store => "store",
            Mode::Cache => "cache",
        }
    }

    /// Anything that is not a cache is a store: a row older than modes, or one
    /// from a newer node, keeps its data rather than being read as something
    /// that may lose it.
    pub fn parse(text: &str) -> Self {
        match text {
            "cache" => Mode::Cache,
            _ => Mode::Store,
        }
    }

    pub fn keeps_data(self) -> bool {
        self == Mode::Store
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    pub service_id: String,
    pub engine: Engine,
    pub mode: Mode,
    /// The major version, as the image tags spell it.
    pub version: String,
    pub admin_user: String,
    pub admin_password: String,
    pub database_name: String,
    pub replication_user: String,
    pub replication_password: String,
    /// Which slot accepts writes.
    pub primary_slot: u32,
    /// Where the primary answers, when this node was **told** rather
    /// than being able to work it out.
    ///
    /// `None` on the node that owns the database: it derives the
    /// address from its own rows, and a stored copy would be a second
    /// answer able to go stale. `Some` on a node holding a standby,
    /// which has no row for the primary and never will. `None` too on a
    /// node holding the primary for somebody else: it follows nobody.
    pub primary_endpoint: Option<String>,
    /// Who may follow the primary, as CIDRs, when this node was told.
    ///
    /// `None` where the replica rows can answer it, which is the owner.
    /// `Some` on a node holding the primary for somebody else, whose rows
    /// name its own slots and nothing about where the standbys are.
    pub replication_from: Option<Vec<String>>,
    /// The name it answers to, as the owner computes it.
    ///
    /// `None` on the owner, which derives it or reads the one somebody
    /// chose off its port row. `Some` on a node holding a copy for it: a
    /// chosen name never travels with the port row, so without this the
    /// copy answered to the derived name while the owner's page said
    /// otherwise.
    pub owner_name: Option<String>,
    /// Whether the owner publishes it on a port, which it opens on itself
    /// and forwards here. `false` on the owner, whose port row says.
    pub owner_published: bool,
    /// Whose domain the qualified name is built from.
    ///
    /// `None` is this node's own. `Some` on a copy held for somebody
    /// else — see migration `0032`: a name that changed with the
    /// machine holding it was no name at all.
    pub owner_domain: Option<String>,
    /// The backup this was restored from, and the moment it was asked to
    /// stop at. Provenance rather than state: Postgres clears
    /// `recovery.signal` itself when recovery finishes, and these stay so
    /// that somebody reading the row in three weeks can tell where it
    /// came from. See `migrations/0041_restored_from.sql`.
    pub restored_from: Option<String>,
    pub recovery_target: Option<String>,
}

impl Database {
    /// What a client connects with, as `user`, at `host`.
    ///
    /// `verify-full` always: encryption without identity is what `require`
    /// buys, and every name this is asked with is on the certificate. The
    /// authority is named only when this node signed it — with a public
    /// one the client's own trust store checks it, and naming a file the
    /// reader does not have is a string that fails. A `rediss://` string
    /// has no parameter every client reads for an authority, so Valkey's
    /// names none.
    pub fn url_as(&self, user: &str, password: &str, host: &str, signs_here: bool) -> String {
        let suffix = match (self.engine, signs_here) {
            (Engine::Valkey, _) => "",
            (Engine::Mysql, true) => "?ssl-mode=VERIFY_IDENTITY&ssl-ca=/etc/wabot/ca.crt",
            (Engine::Mysql, false) => "?ssl-mode=VERIFY_IDENTITY",
            (_, true) => "?sslmode=verify-full&sslrootcert=/etc/wabot/ca.crt",
            (_, false) => "?sslmode=verify-full",
        };
        let url = match self.engine {
            Engine::Valkey => valkey::connection_url(user, password, host, self.engine.port()),
            Engine::Mysql => mysql::connection_url(
                user,
                password,
                host,
                self.engine.port(),
                &self.database_name,
            ),
            _ => postgres::connection_url(
                user,
                password,
                host,
                self.engine.port(),
                &self.database_name,
            ),
        };
        format!("{url}{suffix}")
    }

    /// Whether this copy is the one that accepts writes.
    /// What this copy is, which decides what a deployment does with an
    /// empty volume.
    ///
    /// **Restoring outranks primary.** A database being restored has a
    /// primary slot like any other, and if that were asked first the
    /// deploy path would run `initdb` into the volume a base backup was
    /// meant to be unpacked into — producing an empty database that
    /// starts, answers, and looks exactly like a restore that worked.
    ///
    /// It stops being `Restoring` when the volume holds a cluster:
    /// unpacking happened, recovery is Postgres's business from there,
    /// and `recovery.signal` is deleted by Postgres itself when it
    /// finishes. So this is about the *unpack*, not about the replay.
    pub fn role_of(&self, slot: u32) -> postgres::Role {
        if self.restored_from.is_some() && slot == self.primary_slot {
            return postgres::Role::Restoring;
        }
        match slot == self.primary_slot {
            true => postgres::Role::Primary,
            false => postgres::Role::Standby,
        }
    }
}

/// A slug as a Postgres identifier.
///
/// Hyphens become underscores and a leading digit gets a prefix,
/// because an identifier that needs quoting is one every client has to
/// remember to quote — and the one place it will be forgotten is a
/// connection string somebody types by hand.
pub(crate) fn identifier(slug: &str) -> String {
    let mut identifier: String = slug
        .chars()
        .map(|c| match c.is_ascii_alphanumeric() {
            true => c.to_ascii_lowercase(),
            false => '_',
        })
        .collect();

    if identifier.chars().next().is_none_or(|c| c.is_ascii_digit()) {
        identifier.insert_str(0, "db_");
    }
    // Postgres truncates at 63 bytes and says nothing, so the name in
    // the connection string would stop matching the one it made.
    identifier.truncate(63);
    identifier
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An identifier that needs quoting is one every client has to
    /// remember to quote, and the place it gets forgotten is a
    /// connection string somebody types.
    #[test]
    fn an_identifier_never_needs_quoting() {
        assert_eq!(identifier("orders"), "orders");
        assert_eq!(identifier("orders-api"), "orders_api");
        assert_eq!(identifier("2fa"), "db_2fa");
        assert_eq!(identifier(""), "db_");
        assert_eq!(identifier(&"a".repeat(100)).len(), 63);

        for slug in ["orders", "orders-api", "2fa", "x-1-y"] {
            let identifier = identifier(slug);
            assert!(
                identifier
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
                "{identifier}"
            );
            assert!(!identifier.starts_with(|c: char| c.is_ascii_digit()));
        }
    }

    #[test]
    fn an_image_running_another_version_is_named_and_one_saying_nothing_is_not() {
        let env = |line: &str| vec!["PATH=/usr/local/bin".to_string(), line.to_string()];

        assert_eq!(
            Engine::Postgres.other_version_in(&env("PG_MAJOR=16"), "17"),
            Some("16".to_string())
        );
        assert_eq!(
            Engine::Postgres.other_version_in(&env("PG_MAJOR=17"), "17"),
            None
        );
        assert_eq!(
            Engine::Mysql.other_version_in(&env("MYSQL_MAJOR=8.4"), "8.4"),
            None
        );
        assert_eq!(
            Engine::Mysql.other_version_in(&env("MYSQL_MAJOR=9.1"), "8.4"),
            Some("9.1".to_string())
        );
        assert_eq!(
            Engine::Postgres.other_version_in(&env("PG_VERSION=17.11"), "17"),
            None
        );
        assert_eq!(
            Engine::Postgres.other_version_in(&env("MYSQL_MAJOR=8.4"), "17"),
            None
        );
    }

    /// Read off `valkey:9.1-alpine`, which declares the release and not the
    /// series the row keeps.
    #[test]
    fn a_valkey_release_belongs_to_its_series_and_not_to_another() {
        let env = |line: &str| vec![line.to_string()];
        assert_eq!(
            Engine::Valkey.other_version_in(&env("VALKEY_VERSION=9.1.3"), "9.1"),
            None
        );
        assert_eq!(
            Engine::Valkey.other_version_in(&env("VALKEY_VERSION=9.10.0"), "9.1"),
            Some("9.10.0".to_string())
        );
        assert_eq!(
            Engine::Valkey.other_version_in(&env("VALKEY_VERSION=8.1.4"), "9.1"),
            Some("8.1.4".to_string())
        );
    }

    #[test]
    fn a_redis_image_is_named_under_a_valkey_row_and_a_valkey_one_is_not() {
        let env = |lines: &[&str]| {
            lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            Engine::Valkey.other_engine_in(&env(&["REDIS_VERSION=8.10.3"])),
            Some("Redis")
        );
        assert_eq!(
            Engine::Valkey.other_engine_in(&env(&["VALKEY_VERSION=9.1.3"])),
            None
        );
        assert_eq!(Engine::Valkey.other_engine_in(&env(&[])), None);
        assert_eq!(
            Engine::Postgres.other_engine_in(&env(&["REDIS_VERSION=8.10.3"])),
            None
        );
    }

    #[test]
    fn only_a_row_that_says_cache_may_lose_its_data() {
        assert_eq!(Mode::parse("cache"), Mode::Cache);
        assert_eq!(Mode::parse("store"), Mode::Store);
        assert_eq!(Mode::parse(""), Mode::Store);
        assert_eq!(Mode::parse("tiered"), Mode::Store);
        for mode in [Mode::Store, Mode::Cache] {
            assert_eq!(Mode::parse(mode.as_str()), mode);
        }
    }
}
