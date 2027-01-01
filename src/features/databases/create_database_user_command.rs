use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::database::Engine;
use crate::domain::entities::database_user::{self, Access};
use crate::domain::entities::service::Service;
use crate::features::databases::database_user_created_response::DatabaseUserCreatedResponse;
use crate::infra::deploy::Deployer;
use crate::infra::network::errand::{makes_users, USERS_SINCE};
use crate::infra::repositories::{database_users, databases, replicas};

pub const NOT_A_DATABASE: &str = "that service is not a managed database";
pub const DERIVED: &str = "this database is kept here for the node that owns it, and its users \
     are made there";

/// Whom the user is for decides its name: a person chooses one, and a
/// service's connection is named for the service.
pub enum Named<'a> {
    ByAPerson(&'a str),
    ForAService(&'a Service),
}

pub struct CreateDatabaseUser<'a> {
    pub service: &'a Service,
    pub named: Named<'a>,
    pub access: Access,
}

impl CreateDatabaseUser<'_> {
    /// **A user works the moment it is said to exist**, as a bucket's key
    /// does: the row is written, the running server is told, and a server
    /// that refuses takes the row back. One that is not running, or runs
    /// on another node, has it when it starts or when that node hears.
    pub async fn run(
        &self,
        database: &SqliteDatabase,
        deployer: &Deployer,
    ) -> Result<DatabaseUserCreatedResponse, String> {
        let row = databases::of_service(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?
            .ok_or(NOT_A_DATABASE)?;
        if !self.service.is_ours() || row.primary_endpoint.is_some() {
            return Err(DERIVED.into());
        }
        if row.engine != Engine::Postgres {
            return Err(format!(
                "A {} database has only its administrator: users with less are made for \
                 PostgreSQL so far.",
                row.engine.label()
            ));
        }
        self.held_by_a_node_that_makes_users(database, row.primary_slot)
            .await?;
        let name = match self.named {
            Named::ByAPerson(asked) => database_user::name_from(
                asked,
                &[row.admin_user.as_str(), row.replication_user.as_str()],
            )?,
            Named::ForAService(service) => database_user::name_for_service(&service.slug),
        };
        let user = database_users::create(database, &self.service.id, &name, self.access)
            .await
            .map_err(|error| error.to_string())?;
        match deployer.apply_users(self.service).await {
            Ok(written) => Ok(DatabaseUserCreatedResponse { user, written }),
            Err(reason) => {
                let _ = database_users::delete(database, &user.id).await;
                Err(format!("The database did not take the user: {reason}"))
            }
        }
    }

    async fn held_by_a_node_that_makes_users(
        &self,
        database: &SqliteDatabase,
        primary_slot: u32,
    ) -> Result<(), String> {
        let elsewhere = replicas::of_service(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|replica| replica.slot == primary_slot)
            .and_then(|replica| replica.node_id);
        let Some(node_id) = elsewhere else {
            return Ok(());
        };
        let node = crate::infra::network::find(database, &node_id)
            .await
            .map_err(|error| error.to_string())?;
        match node {
            Some(node) if makes_users(node.version.as_deref()) => Ok(()),
            Some(node) => Err(format!(
                "{} runs this database's primary and makes users from {USERS_SINCE} on.",
                node.name
            )),
            None => Err("the node running this database's primary is not known here".into()),
        }
    }
}
