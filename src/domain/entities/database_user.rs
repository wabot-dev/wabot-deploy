//! A user of a managed database that is not its administrator.
//!
//! The administrator is the engine's own superuser, minted with the
//! database, and until this it was the only way in: every service that
//! read one table held what could drop them all. A user is made for one
//! reader — a service of the project, or whatever a person names — and
//! holds one of three things, least first.

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Access {
    /// Reads every table and changes nothing.
    Read,
    /// Reads and writes rows, and makes or alters no table.
    Write,
    /// Everything inside the database, tables included, and nothing of
    /// the server: no user, no other database, no file.
    All,
}

impl Access {
    pub const OFFERED: [Access; 3] = [Access::Read, Access::Write, Access::All];

    pub fn as_str(self) -> &'static str {
        match self {
            Access::Read => "read",
            Access::Write => "write",
            Access::All => "all",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "read" => Some(Access::Read),
            "write" => Some(Access::Write),
            "all" => Some(Access::All),
            _ => None,
        }
    }

    /// A row this node cannot read grants the least: more than was asked
    /// is the wrong way to be wrong.
    pub fn kept(text: &str) -> Self {
        Self::parse(text).unwrap_or(Access::Read)
    }

    pub fn label(self) -> &'static str {
        match self {
            Access::Read => "Reads",
            Access::Write => "Reads and writes",
            Access::All => "Everything in the database",
        }
    }

    pub fn in_words(self) -> &'static str {
        match self {
            Access::Read => "reading every table and changing nothing",
            Access::Write => "reading and writing rows, and making no table",
            Access::All => "everything inside the database, its tables included",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseUser {
    pub id: String,
    /// The database's service.
    pub service_id: String,
    pub name: String,
    pub password: String,
    pub access: Access,
}

/// What a user made for a service's connection is called. A person's
/// cannot begin this way, so the two never meet.
pub const FOR_A_SERVICE: &str = "svc_";

/// The longest a name may be: MySQL stops one at 32 characters, and one
/// length everywhere is one rule to remember.
pub const LONGEST: usize = 32;

/// The user a service connects as: its slug, in the letters an engine
/// takes unquoted. A slug too long to fit keeps its beginning and a mark
/// of the whole, so two long names that begin alike are still two users.
pub fn name_for_service(slug: &str) -> String {
    let plain: String = slug
        .chars()
        .map(|c| match c.is_ascii_alphanumeric() {
            true => c.to_ascii_lowercase(),
            false => '_',
        })
        .collect();
    let room = LONGEST - FOR_A_SERVICE.len();
    match plain.len() <= room {
        true => format!("{FOR_A_SERVICE}{plain}"),
        false => {
            let mark: String = Sha256::digest(slug.as_bytes())
                .iter()
                .take(4)
                .map(|byte| format!("{byte:02x}"))
                .collect();
            format!("{FOR_A_SERVICE}{}_{mark}", &plain[..room - mark.len() - 1])
        }
    }
}

/// A name a person chose, or why it cannot be one.
///
/// Lowercase letters, digits and underscores, because that is what all
/// three engines take without quoting and what a connection string
/// carries without escaping — so the name is never text a statement has
/// to defend itself against.
pub fn name_from(asked: &str, taken_by_the_engine: &[&str]) -> Result<String, String> {
    let name = asked.trim().to_ascii_lowercase();
    if name.len() < 2 || name.len() > LONGEST {
        return Err(format!("A user's name is 2 to {LONGEST} characters."));
    }
    if !name.starts_with(|c: char| c.is_ascii_lowercase())
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    {
        return Err(
            "A user's name is lowercase letters, digits and underscores, and begins with a letter."
                .into(),
        );
    }
    const KEPT: [&str; 8] = [
        "root",
        "postgres",
        "mysql",
        "default",
        "admin",
        "public",
        "sys",
        "replication",
    ];
    if name.starts_with(FOR_A_SERVICE)
        || name.starts_with("pg_")
        || name.starts_with("wabot_")
        || KEPT.contains(&name.as_str())
        || taken_by_the_engine.contains(&name.as_str())
    {
        return Err(format!(
            "\"{name}\" is a name the database keeps for itself or for a service's connection."
        ));
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_connects_as_a_user_named_for_it() {
        assert_eq!(name_for_service("api"), "svc_api");
        assert_eq!(name_for_service("order-worker"), "svc_order_worker");
    }

    #[test]
    fn two_long_services_that_begin_alike_are_two_users() {
        let one = name_for_service("a-very-long-service-name-for-billing-eu");
        let other = name_for_service("a-very-long-service-name-for-billing-us");
        assert_ne!(one, other);
        for name in [&one, &other] {
            assert_eq!(name.len(), LONGEST, "{name}");
            assert!(name.starts_with("svc_a_very_long_service"), "{name}");
        }
    }

    /// A name goes into a statement and into a connection string as it
    /// is, so what could end either is refused here and nowhere else.
    #[test]
    fn a_name_that_a_statement_would_have_to_escape_is_refused() {
        for asked in [
            "a",
            "Robert'); DROP TABLE students;--",
            "with space",
            "with-dash",
            "9lives",
            "quo\"te",
            "at@host",
            "an_exceedingly_long_name_for_a_user",
        ] {
            assert!(name_from(asked, &[]).is_err(), "{asked}");
        }
        assert_eq!(name_from(" Reports ", &[]), Ok("reports".to_string()));
    }

    #[test]
    fn a_name_the_database_keeps_is_not_a_persons_to_take() {
        for asked in [
            "root",
            "postgres",
            "svc_api",
            "pg_monitor",
            "wabot_users",
            "orders",
        ] {
            assert!(
                name_from(asked, &["orders", "replicator"]).is_err(),
                "{asked}"
            );
        }
    }

    #[test]
    fn an_access_this_node_cannot_read_is_the_least() {
        assert_eq!(Access::kept("owner"), Access::Read);
        for access in Access::OFFERED {
            assert_eq!(Access::parse(access.as_str()), Some(access));
        }
        assert!(Access::Read < Access::Write && Access::Write < Access::All);
    }
}
