use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::connection::Connection;
use crate::domain::entities::service::Service;
use crate::features::buckets::delete_bucket_key_command::DeleteBucketKey;
use crate::features::databases::delete_database_user_command::DeleteDatabaseUser;
use crate::features::services::env_applied_response::EnvAppliedResponse;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{connections, database_users, object_stores, releases, services};

pub struct DisconnectService<'a> {
    pub service: &'a Service,
    pub connection: &'a Connection,
}

impl DisconnectService<'_> {
    /// The credential goes with the connection: the database drops the
    /// user and ends what it had open, and the store deletes the key. So
    /// what the service still runs with stops working at once, before its
    /// next deployment takes the variables away.
    pub async fn run(
        &self,
        database: &SqliteDatabase,
        deployer: &Deployer,
    ) -> Result<EnvAppliedResponse, String> {
        if self.connection.service_id != self.service.id {
            return Err("that connection is not this service's".into());
        }
        let target = services::find(database, &self.connection.target_id)
            .await
            .map_err(|error| error.to_string())?;
        if let Some(target) = &target {
            if let Some(id) = &self.connection.database_user_id {
                let user = database_users::find(database, id)
                    .await
                    .map_err(|error| error.to_string())?;
                if let Some(user) = user {
                    DeleteDatabaseUser {
                        service: target,
                        user: &user,
                        with_its_connection: true,
                    }
                    .run(database, deployer)
                    .await?;
                }
            }
            if let Some(id) = &self.connection.bucket_key_id {
                let key = object_stores::keys_of_store(database, &target.id)
                    .await
                    .map_err(|error| error.to_string())?
                    .into_iter()
                    .find(|key| &key.id == id);
                if let Some(key) = key {
                    DeleteBucketKey {
                        service: target,
                        key: &key,
                    }
                    .run(database)
                    .await?;
                }
            }
        }
        connections::delete(database, &self.connection.id)
            .await
            .map_err(|error| error.to_string())?;
        Ok(EnvAppliedResponse {
            service_id: self.service.id.clone(),
            release_id: releases::of_service(database, &self.service.id)
                .await
                .map_err(|error| error.to_string())?
                .into_iter()
                .find(|release| release.deployed_at.is_some())
                .map(|release| release.id),
        })
    }
}
