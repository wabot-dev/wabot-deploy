use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::features::dns::describe_zones_command::DescribeZones;
use crate::features::dns::zones_response::ZonesResponse;
use crate::infra::repositories::access;

pub async fn run(
    database: &SqliteDatabase,
    account: &Account,
    project: &str,
) -> Result<ZonesResponse, String> {
    if !node_user::belongs_here(account) {
        return Err("that is not this console's to see".into());
    }
    let (project, allowed) = access::find_project(database, account, project)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "could not read a project");
            "the zones could not be read".to_string()
        })?
        .ok_or_else(|| "no such project".to_string())?;
    DescribeZones {
        project: &project,
        editable: allowed.may_deploy() && project.is_ours(),
    }
    .run(database)
    .await
}

#[cfg(test)]
mod tests {
    use crate::domain::values::capability::Capability;
    use crate::features::dns::create_zone_request::CreateZoneRequest;
    use crate::infra::config::Config;
    use crate::infra::network::capability;
    use crate::infra::repositories::projects;
    use wabot::prelude::Container;

    /// The list said Answered, beside a page of the same zone saying that
    /// nobody answered for it yet, on a node listening on no port: each
    /// read "answered" off what the listener would load. Met on the VM on
    /// 2026-12-21, when an agent was told the same.
    #[tokio::test]
    async fn a_zone_is_not_called_answered_on_a_node_whose_dns_is_off() {
        let organisation = crate::features::fixtures::organisation().await;
        let database = &organisation.database;
        let operator = &organisation.operator;
        crate::infra::network::ensure_self(database, &Config::default())
            .await
            .expect("this node");
        let site = projects::create(database, "Site").await.expect("project");
        crate::features::dns::node_user_create_zone::run(
            database,
            &Container::new(),
            operator,
            &CreateZoneRequest {
                project: site.slug.clone(),
                name: "site.example".into(),
            },
        )
        .await
        .expect("a zone");
        let answered = || async {
            let listed = super::run(database, operator, &site.slug)
                .await
                .expect("the list");
            let seen = crate::features::dns::node_user_see_zone::run(
                database,
                operator,
                &site.slug,
                "site.example",
            )
            .await
            .expect("the zone");
            (listed.zones[0].answered_here, seen.answered_here)
        };

        capability::set_provides(database, Capability::Dns, false)
            .await
            .expect("off");
        assert_eq!(answered().await, (false, false));
        capability::set_provides(database, Capability::Dns, true)
            .await
            .expect("on");
        assert_eq!(answered().await, (true, true));
    }
}
