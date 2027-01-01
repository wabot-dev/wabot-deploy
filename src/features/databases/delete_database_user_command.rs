use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::database_user::DatabaseUser;
use crate::domain::entities::service::Service;
use crate::features::databases::create_database_user_command::DERIVED;
use crate::infra::deploy::{Deployer, UsersWritten};
use crate::infra::repositories::{connections, database_users, services};

pub struct DeleteDatabaseUser<'a> {
    pub service: &'a Service,
    pub user: &'a DatabaseUser,
    /// The connection it was made for is going with it, so it is no
    /// reason to keep it.
    pub with_its_connection: bool,
}

impl DeleteDatabaseUser<'_> {
    /// Off the rows and then out of the server, which drops it and ends
    /// what it had open. A server that could not be told still has it
    /// until its next deployment, and the answer says so rather than
    /// calling it gone.
    pub async fn run(
        &self,
        database: &SqliteDatabase,
        deployer: &Deployer,
    ) -> Result<UsersWritten, String> {
        if self.user.service_id != self.service.id {
            return Err("that user is not this database's".into());
        }
        if !self.service.is_ours() {
            return Err(DERIVED.into());
        }
        if !self.with_its_connection {
            let held = connections::to_target(database, &self.service.id)
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|connection| connection.database_user_id.as_deref() == Some(&*self.user.id));
            if let Some(held) = held {
                let by = services::find(database, &held.service_id)
                    .await
                    .map_err(|error| error.to_string())?
                    .map_or(held.service_id, |service| service.slug);
                return Err(format!(
                    "\"{by}\" connects as this user. Disconnect it first, and the user goes with \
                     the connection."
                ));
            }
        }
        database_users::delete(database, &self.user.id)
            .await
            .map_err(|error| error.to_string())?;
        deployer.apply_users(self.service).await.map_err(|reason| {
            format!(
                "The user is off the list, and the database still has it until its next \
                 deployment: {reason}"
            )
        })
    }
}
