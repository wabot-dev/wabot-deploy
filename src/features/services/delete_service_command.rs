use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::services::disconnect_service_command::DisconnectService;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::{connections, services};

pub struct DeleteService<'a> {
    pub project: &'a Project,
    pub service: &'a Service,
    /// The service's own slug, typed. Checked here rather than trusted
    /// from the form: `required` is a courtesy the browser extends.
    pub confirm: &'a str,
}

impl DeleteService<'_> {
    /// **In order: the container, then the storage, then the rows.** The
    /// container id is derived from the rows, so deleting the rows first
    /// loses the handle and nothing could ever clean them up again.
    pub async fn run(&self, database: &SqliteDatabase, deployer: &Deployer) -> Result<(), String> {
        if self.confirm.trim() != self.service.slug {
            return Err("type the service's name to confirm the deletion".into());
        }
        self.nothing_is_connected_to_it(database).await?;
        // Its own connections go first, while the rows still say which
        // credential was made for it: a user or a key left behind opens
        // something for a service that is no longer there.
        for connection in connections::of_service(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?
        {
            let gone = DisconnectService {
                service: self.service,
                connection: &connection,
            }
            .run(database, deployer)
            .await;
            if let Err(reason) = gone {
                tracing::warn!(service = %self.service.slug, %reason, "a connection's credential outlived its service");
            }
        }

        let torn = deployer.tear_down(self.project, self.service).await;
        deployer.discard_storage(self.project, self.service).await;
        services::delete(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?;
        drop(torn);
        // After the rows, not with the teardown: the names are dropped
        // with them, and this is what tells the other nodes that answered
        // for them to stop.
        deployer.sync_routes().await;
        Ok(())
    }

    /// A database or a store other services hold a connection to is not
    /// deleted from under them, as a shared group a service takes is not:
    /// each would go on running with variables that lead nowhere.
    async fn nothing_is_connected_to_it(&self, database: &SqliteDatabase) -> Result<(), String> {
        let held = connections::to_target(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?;
        let mut by: Vec<String> = Vec::new();
        for connection in held {
            let slug = services::find(database, &connection.service_id)
                .await
                .map_err(|error| error.to_string())?
                .map_or(connection.service_id, |service| service.slug);
            if !by.contains(&slug) {
                by.push(slug);
            }
        }
        match by.is_empty() {
            true => Ok(()),
            false => Err(format!(
                "{} connected to \"{}\": disconnect {} first.",
                match by.len() {
                    1 => format!("\"{}\" is", by[0]),
                    _ => format!("{} are", by.join(", ")),
                },
                self.service.slug,
                match by.len() {
                    1 => "it",
                    _ => "them",
                }
            )),
        }
    }
}
