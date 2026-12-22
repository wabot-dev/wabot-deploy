use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::features::databases::create_database_request::CreateDatabaseRequest;
use crate::infra::deploy::Deployer;
use crate::infra::repositories::access;

pub async fn run(
    database: &SqliteDatabase,
    deployer: &Deployer,
    account: &Account,
    asked: &CreateDatabaseRequest,
) -> Result<(Project, Service), String> {
    if !node_user::belongs_here(account) {
        return Err("that is not this console's to make".into());
    }

    let Some((project, allowed)) = access::find_project(database, account, &asked.project)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err("no such project".into());
    };
    if !allowed.may_deploy() {
        return Err("you cannot deploy in this project".into());
    }

    // Blank is not "no ceiling" here. An unbounded database on a node
    // with one core is the node, so the form's empty answer is the
    // form's default answer.
    let memory_limit = crate::domain::policies::presets::parse(&asked.memory)?
        .unwrap_or(crate::features::databases::create_database_command::DEFAULT_PRESET);

    let on = match asked.on.trim() {
        "" => None,
        id => match crate::infra::network::candidates_for(
            database,
            crate::domain::values::capability::Capability::Store,
        )
        .await
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|node| node.id == id)
        {
            Some(node) if node.is_self => None,
            Some(node) => Some(node),
            None => return Err("that node has not agreed to keep data for this one".into()),
        },
    };
    deployer
        .room_to_make(
            &project,
            on.as_ref(),
            crate::domain::entities::service::Ceilings {
                memory: memory_limit,
                ..Default::default()
            },
            None,
        )
        .await?;

    let (service, _) = crate::features::databases::create_database_command::CreateDatabase {
        project_id: &project.id,
        name: &asked.name,
        engine: crate::domain::entities::database::Engine::parse(&asked.engine),
        version: &asked.version,
        memory_limit,
        image: asked.image.as_deref(),
        on: on.as_ref().map(|node| node.id.as_str()),
        mode: crate::domain::entities::database::Mode::parse(&asked.mode),
    }
    .run(database)
    .await
    .map_err(|error| error.to_string())?;
    crate::infra::repositories::allowlists::set(
        database,
        &crate::domain::values::allowlist::Door::Service(service.id.clone()),
        &asked.allowlist,
    )
    .await
    .map_err(|error| error.to_string())?;

    Ok((project, service))
}
