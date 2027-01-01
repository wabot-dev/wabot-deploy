use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::bucket::Bucket;
use crate::domain::entities::connection::{self, Connection, Field};
use crate::domain::entities::database_user::Access;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::buckets::create_bucket_key_command::CreateBucketKey;
use crate::features::buckets::create_bucket_key_request::CreateBucketKeyRequest;
use crate::features::databases::create_database_user_command::{CreateDatabaseUser, Named};
use crate::features::services::connect_service_request::ConnectServiceRequest;
use crate::features::services::env_applied_response::EnvAppliedResponse;
use crate::features::services::service_connected_response::ServiceConnectedResponse;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{
    connections, database_users, databases, object_stores, releases, services,
};

pub struct ConnectService<'a> {
    pub project: &'a Project,
    pub service: &'a Service,
    pub asked: &'a ConnectServiceRequest,
}

/// What the service is to be connected to, found in its own project.
pub enum Target {
    Database(Service),
    Bucket(Service, Bucket),
}

/// A connection that may be made: what to, the variables it sets, and
/// the one the service already has to the same thing.
pub struct Checked {
    pub target: Target,
    pub variables: Vec<(String, Field)>,
    pub had: Option<Connection>,
}

impl ConnectService<'_> {
    /// **A credential of its own, and a reference to it.** The service is
    /// given a user on the database, or a key to the bucket, that nothing
    /// else holds and that may do only what was asked; its variables name
    /// the facts they take and the node sets them when it deploys. Nobody
    /// is shown the secret, because nobody needs it.
    ///
    /// Asked again of a connection it has, the variables are replaced and
    /// a database's user is kept with what it may now do: dropping it
    /// would hand the tables it made to the administrator.
    pub async fn run(
        &self,
        database: &SqliteDatabase,
        deployer: &Deployer,
    ) -> Result<ServiceConnectedResponse, String> {
        let Checked {
            target,
            variables,
            had,
        } = self.checked(database).await?;
        let (credential, written, connection_id, changed) = match (&target, had) {
            (Target::Database(held), Some(had)) => {
                let access = self.database_access()?;
                let user = match &had.database_user_id {
                    Some(id) => database_users::find(database, id)
                        .await
                        .map_err(|error| error.to_string())?,
                    None => None,
                }
                .ok_or("this connection has lost its user: disconnect it and connect again")?;
                let written = match user.access == access {
                    true => None,
                    false => {
                        database_users::set_access(database, &user.id, access)
                            .await
                            .map_err(|error| error.to_string())?;
                        Some(deployer.apply_users(held).await.map_err(|reason| {
                            format!("The database did not take the change: {reason}")
                        })?)
                    }
                };
                (user.name, written, had.id, true)
            }
            (Target::Bucket(held, bucket), Some(had)) => {
                let key = object_stores::keys(database, &bucket.id)
                    .await
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .find(|key| Some(&key.id) == had.bucket_key_id.as_ref())
                    .ok_or("this connection has lost its key: disconnect it and connect again")?;
                if key.access.as_str() != self.bucket_access()? {
                    return Err(format!(
                        "\"{}\" already holds a key to {}/{} that {}. A key's access is not \
                         changed: disconnect it and connect again.",
                        self.service.slug,
                        held.slug,
                        bucket.name,
                        match key.access.can_write() {
                            true => "reads and writes",
                            false => "only reads",
                        }
                    ));
                }
                (key.name, None, had.id, true)
            }
            (Target::Database(held), None) => {
                let access = self.database_access()?;
                let made = CreateDatabaseUser {
                    service: held,
                    named: Named::ForAService(self.service),
                    access,
                }
                .run(database, deployer)
                .await?;
                let connection = self.connection(held, None, Some(made.user.id.clone()), None);
                if let Err(error) = connections::create(database, &connection).await {
                    let _ = database_users::delete(database, &made.user.id).await;
                    let _ = deployer.apply_users(held).await;
                    return Err(error.to_string());
                }
                (made.user.name, Some(made.written), connection.id, false)
            }
            (Target::Bucket(held, bucket), None) => {
                let access = self.bucket_access()?;
                let key = CreateBucketKey {
                    service: held,
                    bucket,
                    asked: &CreateBucketKeyRequest {
                        name: format!("svc-{}", self.service.slug),
                        access: access.to_string(),
                    },
                }
                .run(database)
                .await?;
                let connection =
                    self.connection(held, Some(bucket.id.clone()), None, Some(key.id.clone()));
                if let Err(error) = connections::create(database, &connection).await {
                    let _ = object_stores::delete_key(database, &key.id).await;
                    return Err(error.to_string());
                }
                (
                    format!("svc-{}", self.service.slug),
                    None,
                    connection.id,
                    false,
                )
            }
        };
        connections::set_variables(database, &connection_id, &variables)
            .await
            .map_err(|error| error.to_string())?;

        Ok(ServiceConnectedResponse {
            applied: EnvAppliedResponse {
                service_id: self.service.id.clone(),
                release_id: releases::of_service(database, &self.service.id)
                    .await
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .find(|release| release.deployed_at.is_some())
                    .map(|release| release.id),
            },
            credential,
            written,
            changed,
        })
    }

    /// Everything that can be refused without changing anything, so
    /// that whoever asks a person first asks only about what can be done.
    pub async fn checked(&self, database: &SqliteDatabase) -> Result<Checked, String> {
        let target = self.target(database).await?;
        let (held, fields): (&Service, &[Field]) = match &target {
            Target::Database(held) => (held, &Field::OF_A_DATABASE),
            Target::Bucket(held, _) => (held, &Field::OF_A_BUCKET),
        };
        let bucket_id = match &target {
            Target::Bucket(_, bucket) => Some(bucket.id.clone()),
            Target::Database(_) => None,
        };
        match &target {
            Target::Database(_) => self.database_access().map(|_| ())?,
            Target::Bucket(..) => self.bucket_access().map(|_| ())?,
        }
        let variables = connection::variables_from(&self.asked.variables, fields)?;
        let existing = connections::of_service(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?;
        let had = existing
            .iter()
            .find(|held_already| {
                held_already.target_id == held.id && held_already.bucket_id == bucket_id
            })
            .cloned();
        self.names_are_free(&variables, &existing, had.as_ref())?;
        if let (Target::Database(held), true) = (
            &target,
            variables.iter().any(|(_, field)| *field == Field::UrlRead),
        ) {
            let row = databases::of_service(database, &held.id)
                .await
                .map_err(|error| error.to_string())?;
            if !row.is_some_and(|row| row.engine.has_standbys()) {
                return Err(format!(
                    "\"{}\" has no read-only copies, so there is no url-read: use url.",
                    held.slug
                ));
            }
        }
        Ok(Checked {
            target,
            variables,
            had,
        })
    }

    /// In this service's own project and nowhere else: a slug from
    /// another would hand this service somebody else's data.
    pub async fn target(&self, database: &SqliteDatabase) -> Result<Target, String> {
        if self.service.kind.is_managed() {
            return Err("a managed database or a store connects to nothing".into());
        }
        if !self.service.is_ours() {
            return Err("this service is administered from the node that sent it".into());
        }
        let named = self.asked.to.trim();
        let found = services::all(database, Some(&self.project.id))
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|service| service.slug == named)
            .ok_or_else(|| {
                format!(
                    "Project \"{}\" has no database or store \"{named}\".",
                    self.project.slug
                )
            })?;
        let bucket = self
            .asked
            .bucket
            .as_deref()
            .map(str::trim)
            .filter(|bucket| !bucket.is_empty());
        if found.kind.is_store() {
            let Some(wanted) = bucket else {
                return Err(format!(
                    "\"{named}\" is a store: name the bucket of it to connect to."
                ));
            };
            let bucket = object_stores::buckets(database, &found.id)
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|bucket| bucket.name.to_string() == wanted)
                .ok_or_else(|| format!("\"{named}\" has no bucket \"{wanted}\"."))?;
            return Ok(Target::Bucket(found, bucket));
        }
        if found.kind.is_database() && found.kind.engine().is_some() {
            if bucket.is_some() {
                return Err(format!("\"{named}\" is a database and has no buckets."));
            }
            return Ok(Target::Database(found));
        }
        Err(format!(
            "\"{named}\" is neither a managed database nor a store: a connection is to one of \
             those."
        ))
    }

    fn database_access(&self) -> Result<Access, String> {
        Access::parse(&self.asked.access).ok_or_else(|| {
            "A connection to a database is read, write or all: say which as access.".to_string()
        })
    }

    fn bucket_access(&self) -> Result<&'static str, String> {
        match self.asked.access.trim() {
            "read" => Ok("read_only"),
            "write" => Ok("read_write"),
            _ => Err("A connection to a bucket is read or write: say which as access.".into()),
        }
    }

    /// A name the service sets itself would win over the connection, and
    /// one another connection sets would be whichever was read last.
    fn names_are_free(
        &self,
        variables: &[(String, Field)],
        existing: &[Connection],
        had: Option<&Connection>,
    ) -> Result<(), String> {
        for (name, _) in variables {
            if self.service.env.contains_key(name) {
                return Err(format!(
                    "{name} is set on \"{}\" itself, and what a service sets itself wins: remove \
                     it there or give the connection another name.",
                    self.service.slug
                ));
            }
            let elsewhere = existing
                .iter()
                .filter(|other| Some(&other.id) != had.map(|had| &had.id))
                .any(|other| other.variables.iter().any(|(taken, _)| taken == name));
            if elsewhere {
                return Err(format!(
                    "{name} is already set by another connection of \"{}\".",
                    self.service.slug
                ));
            }
        }
        Ok(())
    }

    fn connection(
        &self,
        held: &Service,
        bucket_id: Option<String>,
        database_user_id: Option<String>,
        bucket_key_id: Option<String>,
    ) -> Connection {
        Connection {
            id: format!("cn-{}", wabot::prelude::password::generate(12)),
            service_id: self.service.id.clone(),
            target_id: held.id.clone(),
            bucket_id,
            database_user_id,
            bucket_key_id,
            variables: Vec::new(),
        }
    }
}
