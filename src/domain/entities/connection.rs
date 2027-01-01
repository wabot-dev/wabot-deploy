//! What a service holds of a database or a bucket of its own project.
//!
//! **A reference, never a value.** A connection names the thing and which
//! of its facts each variable takes, and the node works the values out
//! when it deploys the service. A string copied once goes stale the day
//! the database's name or the authority signing its certificate changes,
//! and nothing says why the service stopped connecting.

/// One fact about what is connected to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Url,
    UrlRead,
    Host,
    Port,
    User,
    Password,
    Database,
    Endpoint,
    Region,
    Bucket,
    AccessKey,
    SecretKey,
}

impl Field {
    pub const OF_A_DATABASE: [Field; 7] = [
        Field::Url,
        Field::UrlRead,
        Field::Host,
        Field::Port,
        Field::User,
        Field::Password,
        Field::Database,
    ];

    pub const OF_A_BUCKET: [Field; 5] = [
        Field::Endpoint,
        Field::Region,
        Field::Bucket,
        Field::AccessKey,
        Field::SecretKey,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Field::Url => "url",
            Field::UrlRead => "url-read",
            Field::Host => "host",
            Field::Port => "port",
            Field::User => "user",
            Field::Password => "password",
            Field::Database => "database",
            Field::Endpoint => "endpoint",
            Field::Region => "region",
            Field::Bucket => "bucket",
            Field::AccessKey => "access-key",
            Field::SecretKey => "secret-key",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::OF_A_DATABASE
            .into_iter()
            .chain(Self::OF_A_BUCKET)
            .find(|field| field.as_str() == text.trim().to_ascii_lowercase())
    }

    pub fn offered(fields: &[Field]) -> String {
        fields
            .iter()
            .map(|field| field.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: String,
    /// The service that connects.
    pub service_id: String,
    /// The database or the store it connects to.
    pub target_id: String,
    pub bucket_id: Option<String>,
    /// The credential made for it, which goes when it does.
    pub database_user_id: Option<String>,
    pub bucket_key_id: Option<String>,
    pub variables: Vec<(String, Field)>,
}

/// The variables a connection sets, read off `KEY=field` pairs, or why
/// they cannot be: a field its kind of thing does not have, a name twice.
pub fn variables_from(
    asked: &[(String, String)],
    offered: &[Field],
) -> Result<Vec<(String, Field)>, String> {
    if asked.is_empty() {
        return Err(format!(
            "Name at least one variable and what it takes, as in DATABASE_URL=url. It may take: {}.",
            Field::offered(offered)
        ));
    }
    let mut variables: Vec<(String, Field)> = Vec::with_capacity(asked.len());
    for (name, field) in asked {
        let Some(field) = Field::parse(field).filter(|field| offered.contains(field)) else {
            return Err(format!(
                "{name} asks for \"{field}\", which this does not have. It has: {}.",
                Field::offered(offered)
            ));
        };
        if variables.iter().any(|(taken, _)| taken == name) {
            return Err(format!("{name} is named twice."));
        }
        variables.push((name.clone(), field));
    }
    Ok(variables)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(lines: &[(&str, &str)]) -> Vec<(String, String)> {
        lines
            .iter()
            .map(|(name, field)| (name.to_string(), field.to_string()))
            .collect()
    }

    #[test]
    fn a_variable_takes_only_what_the_thing_connected_to_has() {
        let database = variables_from(
            &pairs(&[("DATABASE_URL", "url"), ("PGPASSWORD", "Password")]),
            &Field::OF_A_DATABASE,
        )
        .expect("a database's");
        assert_eq!(
            database,
            vec![
                ("DATABASE_URL".to_string(), Field::Url),
                ("PGPASSWORD".to_string(), Field::Password)
            ]
        );
        let refused = variables_from(
            &pairs(&[("S3_SECRET", "secret-key")]),
            &Field::OF_A_DATABASE,
        )
        .expect_err("a bucket's fact asked of a database");
        assert!(refused.contains("url-read"), "{refused}");
        assert!(variables_from(
            &pairs(&[("A", "url"), ("A", "host")]),
            &Field::OF_A_DATABASE
        )
        .is_err());
        assert!(variables_from(&[], &Field::OF_A_BUCKET).is_err());
    }

    #[test]
    fn every_field_reads_back_as_it_is_written() {
        for field in Field::OF_A_DATABASE.into_iter().chain(Field::OF_A_BUCKET) {
            assert_eq!(Field::parse(field.as_str()), Some(field));
        }
        assert_eq!(Field::parse("dsn"), None);
    }
}
