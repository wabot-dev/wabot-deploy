//! The rest of what somebody who deploys does to a service: its ports and
//! names, what it keeps, what it is promised, what it runs, how many
//! copies and where. Each needs control on the project.
//!
//! **Who may connect to a service is in none of these**: it is in
//! `lists_tools`. A name or a port an agent adds is reached by whoever
//! the service's list already lets in, so one added to a service that is
//! open asks its person first; and what takes something away asks, as
//! everywhere.

use std::future::Future;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wabot::prelude::*;
use wabot_feature_mcp::McpRequestContext;

use crate::domain::entities::agent::Agent;
use crate::features::agents::add_port_request::AddPortRequest;
use crate::features::agents::add_volume_request::AddVolumeRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::connection_named_request::ConnectionNamedRequest;
use crate::features::agents::control_tools::{after_asking, deployed, recorded};
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::make_connection_request::MakeConnectionRequest;
use crate::features::agents::move_copy_request::MoveCopyRequest;
use crate::features::agents::port_named_request::PortNamedRequest;
use crate::features::agents::put_redirect_request::PutRedirectRequest;
use crate::features::agents::redirect_named_request::RedirectNamedRequest;
use crate::features::agents::release_named_request::ReleaseNamedRequest;
use crate::features::agents::revision_named_request::RevisionNamedRequest;
use crate::features::agents::set_command_request::SetCommandRequest;
use crate::features::agents::set_copies_request::SetCopiesRequest;
use crate::features::agents::set_env_groups_request::SetEnvGroupsRequest;
use crate::features::agents::set_log_settings_request::SetLogSettingsRequest;
use crate::features::agents::set_name_nodes_request::SetNameNodesRequest;
use crate::features::agents::set_resources_request::SetResourcesRequest;
use crate::features::agents::set_tracking_request::SetTrackingRequest;
use crate::features::agents::volume_named_request::VolumeNamedRequest;
use crate::features::agents::{
    agent_add_port, agent_add_redirect, agent_add_volume, agent_connect_service,
    agent_deploy_release, agent_disconnect_service, agent_move_copy, agent_remove_port,
    agent_remove_redirect, agent_remove_volume, agent_revert_variables, agent_set_command,
    agent_set_copies, agent_set_env_groups, agent_set_log_settings, agent_set_name_nodes,
    agent_set_resources, agent_set_tracking,
};
use crate::shell::auth::parse_env;
use crate::shell::state::ConsoleState;

/// A connection as an agent asks for one: its variables as lines, as a
/// service's own are.
#[derive(Debug, Deserialize, Serialize, Validate)]
pub struct ConnectServiceArgs {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service to give the connection to, as list_services gives it. Not a managed database or a store.")]
    #[min_length(1)]
    pub service: String,
    #[description("The slug of a managed database or a store of buckets in the same project, as list_services gives it.")]
    #[min_length(1)]
    pub to: String,
    #[description("The bucket to connect to, when it is a store: a name list_buckets gives.")]
    pub bucket: Option<String>,
    #[description("What the service may do there. For a database: read (every table, changing nothing), write (reads and writes rows, makes no table) or all (everything inside the database, its tables included, which is what a service that runs its own migrations needs). For a bucket: read or write.")]
    #[is_in("read", "write", "all")]
    pub access: String,
    #[description("The variables to set on the service and what each takes, each as one KEY=field string, such as DATABASE_URL=url. A database has url, url-read (its read-only copies, PostgreSQL), host, port, user, password and database. A bucket has endpoint, region, bucket, access-key and secret-key. You name the variable and never see its value.")]
    pub variables: Vec<String>,
}

#[injectable]
pub struct ServiceTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

impl ServiceTools {
    /// Written in its person's Activity, and its deployment queued.
    async fn changed(&self, what: String, asked: DeploymentAskedResponse) -> String {
        recorded(&self.state, &self.agent, what).await;
        deployed(&self.state, asked).await
    }

    /// The same for what may ask first. A question that is with the
    /// person answers with nothing, and nothing was done.
    async fn changed_after_asking<Act, Acting>(
        &self,
        nothing: &str,
        what: String,
        act: Act,
    ) -> Result<String, String>
    where
        Act: Fn(bool) -> Acting,
        Acting: Future<Output = Result<AgentActedResponse<DeploymentAskedResponse>, String>>,
    {
        match after_asking(&self.request, &self.agent, nothing, act).await? {
            Some(asked) => Ok(self.changed(what, asked).await),
            None => Ok(String::new()),
        }
    }

    async fn said_after_asking<Act, Acting>(
        &self,
        nothing: &str,
        what: String,
        act: Act,
    ) -> Result<String, String>
    where
        Act: Fn(bool) -> Acting,
        Acting: Future<Output = Result<AgentActedResponse<String>, String>>,
    {
        match after_asking(&self.request, &self.agent, nothing, act).await? {
            Some(said) => {
                recorded(&self.state, &self.agent, what).await;
                Ok(said)
            }
            None => Ok(String::new()),
        }
    }
}

#[tools]
impl ServiceTools {
    #[tool("Declare a port of a service, with a hostname to answer HTTPS on, a published TCP port of the node, both or neither, then deploy it if it is running. Who may connect is the service's list, which a person sets in the console: on a service whose list already lets somebody in, a name or a published port asks the person first. Not for a managed database or a store. Needs control on the project.")]
    async fn add_port(&self, args: AddPortRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            "Nothing was opened",
            format!(
                "declared port {} of {} in {}{}",
                args.container_port,
                args.service,
                args.project,
                match args.hostname.as_deref().map(str::trim) {
                    Some(name) if !name.is_empty() => format!(" at {name}"),
                    _ => String::new(),
                }
            ),
            |confirmed| {
                agent_add_port::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Remove a port of a service, by the id describe_service gives it: its hostname stops answering and its published port closes. Asks the person to confirm first. Needs control on the project.")]
    async fn remove_port(&self, args: PortNamedRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            "Nothing was removed",
            format!(
                "removed the port {} of {} in {}",
                args.port, args.service, args.project
            ),
            |confirmed| {
                agent_remove_port::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Send a hostname to one of a service's own hostnames: whoever asks for it is redirected there. Needs control on the project.")]
    async fn add_redirect(&self, args: PutRedirectRequest) -> Result<String, String> {
        let said = agent_add_redirect::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        recorded(
            &self.state,
            &self.agent,
            format!(
                "redirected {} to {} in {}",
                args.hostname.trim(),
                args.to.trim(),
                args.project
            ),
        )
        .await;
        Ok(said)
    }

    #[tool("Remove a redirect of a service: the hostname stops answering. Asks the person to confirm first. Needs control on the project.")]
    async fn remove_redirect(&self, args: RedirectNamedRequest) -> Result<String, String> {
        let state = &self.state;
        self.said_after_asking(
            "Nothing was removed",
            format!(
                "removed the redirect of {} in {}",
                args.hostname.trim(),
                args.project
            ),
            |confirmed| {
                agent_remove_redirect::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Have a service keep a directory between deployments, then deploy it if it is running. The directory starts empty, on the node each copy runs on. Not for a managed database or a store. Needs control on the project.")]
    async fn add_volume(&self, args: AddVolumeRequest) -> Result<String, String> {
        let asked = agent_add_volume::run(&self.state.database, &self.agent, &args).await?;
        Ok(self
            .changed(
                format!(
                    "had {} in {} keep {}",
                    args.service,
                    args.project,
                    args.path.trim()
                ),
                asked,
            )
            .await)
    }

    #[tool("Take a volume off a service, by the id describe_service gives it: it is deployed again without it and stops seeing what it wrote there. The files stay on the node until the service is deleted. Asks the person to confirm first. Needs control on the project.")]
    async fn remove_volume(&self, args: VolumeNamedRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            "Nothing was removed",
            format!(
                "took the volume {} off {} in {}",
                args.volume, args.service, args.project
            ),
            |confirmed| agent_remove_volume::run(&state.database, &self.agent, &args, confirmed),
        )
        .await
    }

    #[tool("Set what a service is promised: memory, CPU and disk. What is left out stays as it is. Refused when it does not fit the nodes its copies run on or its organisation's quota. Deploys it if it is running. Needs control on the project.")]
    async fn set_resources(&self, args: SetResourcesRequest) -> Result<String, String> {
        let asked = agent_set_resources::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        Ok(self
            .changed(
                format!("set what {} in {} is promised", args.service, args.project),
                asked,
            )
            .await)
    }

    #[tool("Set what a service's container runs, as its entrypoint and its command, both at once: a half left out is the image's own. Deploys it if it is running. Not for a managed database or a store. Needs control on the project.")]
    async fn set_command(&self, args: SetCommandRequest) -> Result<String, String> {
        let asked = agent_set_command::run(&self.state.database, &self.agent, &args).await?;
        Ok(self
            .changed(
                format!("set what {} in {} runs", args.service, args.project),
                asked,
            )
            .await)
    }

    #[tool("Set how much of what a service prints is kept, and whether each line is stamped with its time. It takes effect at the service's next deployment and deploys nothing. Needs control on the project.")]
    async fn set_log_settings(&self, args: SetLogSettingsRequest) -> Result<String, String> {
        let said = agent_set_log_settings::run(&self.state.database, &self.agent, &args).await?;
        recorded(
            &self.state,
            &self.agent,
            format!(
                "set how the log of {} in {} is kept",
                args.service, args.project
            ),
        )
        .await;
        Ok(said)
    }

    #[tool("Set which pushed tag counts for a service, and whether a push is deployed on its own. Not for a managed database or a store. Needs control on the project.")]
    async fn set_tracking(&self, args: SetTrackingRequest) -> Result<String, String> {
        let said = agent_set_tracking::run(&self.state.database, &self.agent, &args).await?;
        recorded(
            &self.state,
            &self.agent,
            format!(
                "set what a push to {} in {} does",
                args.service, args.project
            ),
        )
        .await;
        Ok(said)
    }

    #[tool("Connect a service to a managed database or to a bucket of the same project, without you holding what opens it: the node makes a user on the database, or a key to the bucket, for that service alone and with only the access you name, and sets the variables you name to its facts at every deployment, so a name or a certificate that changes is followed. No value is in any answer. Asks the person to confirm first. Called again for a connection the service has, it replaces its variables and what a database's user may do. Users with less than the administrator are for PostgreSQL so far. Needs control on the project.")]
    async fn connect_service(&self, args: ConnectServiceArgs) -> Result<String, String> {
        let state = &self.state;
        let asked = MakeConnectionRequest {
            project: args.project.clone(),
            service: args.service.clone(),
            to: args.to.clone(),
            bucket: args.bucket.clone(),
            access: args.access.clone(),
            variables: parse_env(&args.variables.join("\n"))?,
        };
        let names: Vec<&str> = asked
            .variables
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        self.changed_after_asking(
            "Nothing was connected",
            format!(
                "connected {} in {} to {}{} ({}), setting {}",
                args.service,
                args.project,
                args.to,
                match args.bucket.as_deref().map(str::trim) {
                    Some(bucket) if !bucket.is_empty() => format!("/{bucket}"),
                    _ => String::new(),
                },
                args.access,
                names.join(", ")
            ),
            |confirmed| {
                agent_connect_service::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &asked,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Take a connection away from a service, by the database or the bucket it is to. Its credential there is deleted at once, so what the service is running stops reaching it, and its variables are unset at the next deployment. Asks the person to confirm first. Needs control on the project.")]
    async fn disconnect_service(&self, args: ConnectionNamedRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            "Nothing was disconnected",
            format!(
                "disconnected {} in {} from {}{}",
                args.service,
                args.project,
                args.from,
                match args.bucket.as_deref().map(str::trim) {
                    Some(bucket) if !bucket.is_empty() => format!("/{bucket}"),
                    _ => String::new(),
                }
            ),
            |confirmed| {
                agent_disconnect_service::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Choose which of the project's shared groups of variables a service takes, as the whole list, then deploy it if it is running. Their values are never returned. Needs control on the project.")]
    async fn set_env_groups(&self, args: SetEnvGroupsRequest) -> Result<String, String> {
        let asked = agent_set_env_groups::run(&self.state.database, &self.agent, &args).await?;
        Ok(self
            .changed(
                format!(
                    "set the shared groups of {} in {}: {}",
                    args.service,
                    args.project,
                    match args.groups.is_empty() {
                        true => "none".to_string(),
                        false => args.groups.join(", "),
                    }
                ),
                asked,
            )
            .await)
    }

    #[tool("Deploy one release of a service, by the id describe_service lists: the newest, or an older one, which is what a rollback is. Needs control on the project.")]
    async fn deploy_release(&self, args: ReleaseNamedRequest) -> Result<String, String> {
        let asked = agent_deploy_release::run(&self.state.database, &self.agent, &args).await?;
        Ok(self
            .changed(
                format!(
                    "deployed the release {} of {} in {}",
                    args.release.trim(),
                    args.service,
                    args.project
                ),
                asked,
            )
            .await)
    }

    #[tool("Put a service's variables back as they were at a revision describe_service lists, then deploy it. The whole set is replaced, and no value is returned. Needs control on the project.")]
    async fn revert_variables(&self, args: RevisionNamedRequest) -> Result<String, String> {
        let asked = agent_revert_variables::run(&self.state.database, &self.agent, &args).await?;
        Ok(self
            .changed(
                format!(
                    "put the variables of {} in {} back to an earlier revision",
                    args.service, args.project
                ),
                asked,
            )
            .await)
    }

    #[tool("Set how many copies of a service run, and where the ones this adds go. Refused when they do not fit the node or the organisation's quota. Running fewer asks the person first: the copies over the count are stopped. Needs control on the project.")]
    async fn set_copies(&self, args: SetCopiesRequest) -> Result<String, String> {
        let state = &self.state;
        self.said_after_asking(
            "Nothing was changed",
            format!(
                "set {} in {} to {} copies",
                args.service, args.project, args.copies
            ),
            |confirmed| {
                agent_set_copies::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Move one copy of a service to another node: it is stopped where it runs and started there. Refused for a copy that keeps a volume, a database's primary and a store, which stay where they were made. Asks the person to confirm first. Needs control on the project.")]
    async fn move_copy(&self, args: MoveCopyRequest) -> Result<String, String> {
        let state = &self.state;
        self.said_after_asking(
            "Nothing was moved",
            format!(
                "moved copy #{} of {} in {}",
                args.slot, args.service, args.project
            ),
            |confirmed| {
                agent_move_copy::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }

    #[tool("Choose which public nodes answer for one of a service's hostnames, as the whole list. The name has to resolve to each. Taking a node off asks the person first: the name stops answering there. Needs control on the project.")]
    async fn set_name_nodes(&self, args: SetNameNodesRequest) -> Result<String, String> {
        let state = &self.state;
        self.said_after_asking(
            "Nothing was changed",
            format!(
                "chose the nodes answering for {} in {}",
                args.hostname.trim(),
                args.project
            ),
            |confirmed| {
                agent_set_name_nodes::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await
    }
}
