use wabot::sqlite::SqliteDatabase;

use crate::domain::entities::service::Service;
use crate::domain::entities::volume::Volume;
use crate::infra::network::errand::{keeps_volumes, VOLUMES_SINCE};
use crate::infra::repositories::{replicas, volumes};

pub struct AddServiceVolume<'a> {
    pub service: &'a Service,
    pub asked: &'a crate::features::services::add_service_volume_request::AddServiceVolumeRequest,
}

impl AddServiceVolume<'_> {
    pub async fn run(&self, database: &SqliteDatabase) -> Result<Volume, String> {
        if self.service.kind.is_managed() {
            return Err("a database's storage is the node's to declare".into());
        }
        // A copy elsewhere gets the volume through its errand, and a node
        // too old to read it there would start that copy on nothing.
        for replica in replicas::of_service(database, &self.service.id)
            .await
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|replica| !replica.is_here() && !replica.evicted())
        {
            let Some(node) = replica.node_id.as_deref() else {
                continue;
            };
            let found = crate::infra::network::find(database, node)
                .await
                .map_err(|error| error.to_string())?;
            if !found
                .as_ref()
                .is_some_and(|row| keeps_volumes(row.version.as_deref()))
            {
                return Err(format!(
                    "{} would start #{} without the volume: it keeps one from {VOLUMES_SINCE} on",
                    found.map_or_else(|| node.to_string(), |row| row.name),
                    replica.slot
                ));
            }
        }

        let name = match self.asked.name.trim() {
            "" => self
                .asked
                .path
                .trim()
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
            typed => typed.to_string(),
        };
        volumes::create(database, &self.service.id, &name, &self.asked.path)
            .await
            .map_err(|error| error.to_string())
    }
}
