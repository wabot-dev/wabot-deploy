//! What a project holds beside its services: the variables its services
//! share, where its images are pushed, and the project itself.
//!
//! **The last three are its owner's**, so they are done by an agent
//! holding control whose person is an owner there, each after asking:
//! where its images are pushed, the nodes it leaves for the internet
//! through, and the project itself. Who is in the project, its push
//! tokens, the destinations it may connect to and what agents may hold on
//! it are in no tool. Who may reach its registry is in `lists_tools`.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wabot::prelude::*;
use wabot_feature_mcp::McpRequestContext;

use crate::domain::entities::agent::Agent;
use crate::features::agents::control_tools::{after_asking, deployed, made_as, recipes, recorded};
use crate::features::agents::group_named_request::GroupNamedRequest;
use crate::features::agents::make_env_group_request::MakeEnvGroupRequest;
use crate::features::agents::project_named_request::ProjectNamedRequest;
use crate::features::agents::set_group_variables_request::SetGroupVariablesRequest;
use crate::features::agents::set_project_exits_request::SetProjectExitsRequest;
use crate::features::agents::set_registry_name_request::SetRegistryNameRequest;
use crate::features::agents::{
    agent_create_env_group, agent_delete_env_group, agent_delete_project,
    agent_set_group_variables, agent_set_project_exits, agent_set_registry_domain,
};
use crate::shell::auth::parse_env;
use crate::shell::state::ConsoleState;

/// A group as an agent makes one: lines, as a service's variables are.
#[derive(Debug, Deserialize, Serialize, Validate)]
pub struct MakeGroupArgs {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("What the group is called, such as mail. Letters, digits and dashes.")]
    #[min_length(1)]
    #[max_length(60)]
    pub name: String,
    #[description("Variables it starts with, each as one KEY=value string. A value you were not given is not yours to invent: generate makes one nobody has yet, and one a person holds they type in the console.")]
    pub set: Option<Vec<String>>,
    #[description("Variables whose value the node makes at random and you never see, each as one KEY=method string, such as SESSION_SECRET=hex. The methods are those of set_variables: hex, base64, base64url, password, uuid, and the private keys ed25519, ec-p256 and ec-p384.")]
    pub generate: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, Serialize, Validate)]
pub struct SetGroupVariablesArgs {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The shared group's name, as describe_project gives it.")]
    #[min_length(1)]
    #[max_length(60)]
    pub group: String,
    #[description("Variables to set, each as one KEY=value string.")]
    pub set: Option<Vec<String>>,
    #[description("Variables whose value the node makes at random and you never see, each as one KEY=method string, such as SESSION_SECRET=hex: how two services come to hold the same secret. The methods are those of set_variables: hex, base64, base64url, password, uuid, and the private keys ed25519, ec-p256 and ec-p384. A variable that is already set gets a new value in place of the one it had.")]
    pub generate: Option<Vec<String>>,
    #[description("Names of variables to remove.")]
    pub unset: Option<Vec<String>>,
}

#[injectable]
pub struct ProjectTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

impl ProjectTools {
    async fn said(&self, what: String, said: Option<String>) -> Result<String, String> {
        match said {
            Some(said) => {
                recorded(&self.state, &self.agent, what).await;
                Ok(said)
            }
            None => Ok(String::new()),
        }
    }
}

#[tools]
impl ProjectTools {
    #[tool("Make a shared group of variables in a project, for several services to take, with values you write or ones the node makes and you never see. Values go in and never come out. Needs control on the project.")]
    async fn create_env_group(&self, args: MakeGroupArgs) -> Result<String, String> {
        let set = parse_env(&args.set.unwrap_or_default().join("\n"))?;
        let asked = MakeEnvGroupRequest {
            project: args.project.clone(),
            name: args.name.clone(),
            set,
            generate: recipes(args.generate)?,
        };
        let made = made_as(&asked.generate);
        let said = agent_create_env_group::run(&self.state.database, &self.agent, &asked).await?;
        self.said(
            format!(
                "made the shared group {} in {}{}",
                args.name.trim(),
                args.project,
                match made.is_empty() {
                    true => String::new(),
                    false => format!(", and had the node make {made}"),
                }
            ),
            Some(said),
        )
        .await
    }

    #[tool("Set or remove variables of a shared group, or have the node make a random value for one that you never see, then deploy every running service that takes it. Values go in and never come out: nothing reads one back. Needs control on the project.")]
    async fn set_group_variables(&self, args: SetGroupVariablesArgs) -> Result<String, String> {
        let set = parse_env(&args.set.unwrap_or_default().join("\n"))?;
        let names: Vec<String> = set.iter().map(|(name, _)| name.clone()).collect();
        let generate = recipes(args.generate)?;
        let made = made_as(&generate);
        let asked = SetGroupVariablesRequest {
            project: args.project.clone(),
            group: args.group.clone(),
            set,
            generate,
            unset: args.unset.unwrap_or_default(),
        };
        let changed =
            agent_set_group_variables::run(&self.state.database, &self.agent, &asked).await?;
        let mut parts = Vec::new();
        if !names.is_empty() {
            parts.push(format!("set {}", names.join(", ")));
        }
        if !made.is_empty() {
            parts.push(format!("had the node make {made}"));
        }
        if !asked.unset.is_empty() {
            parts.push(format!("removed {}", asked.unset.join(", ")));
        }
        recorded(
            &self.state,
            &self.agent,
            format!(
                "changed the shared group {} in {}: {}",
                changed.group,
                args.project,
                parts.join("; ")
            ),
        )
        .await;
        let mut unqueued = false;
        for again in changed.redeploy {
            unqueued |= !deployed(&self.state, again).await.is_empty();
        }
        Ok(match unqueued {
            true => format!(
                "{} But a deployment could not be queued: call deploy_service for each.",
                changed.say
            ),
            false => changed.say,
        })
    }

    #[tool("Delete a shared group of variables for good; its values are read back by nothing. Refused while a service takes it. Asks the person to confirm first. Needs control on the project.")]
    async fn delete_env_group(&self, args: GroupNamedRequest) -> Result<String, String> {
        let state = &self.state;
        let said = after_asking(
            &self.request,
            &self.agent,
            "Nothing was deleted",
            |confirmed| agent_delete_env_group::run(&state.database, &self.agent, &args, confirmed),
        )
        .await?;
        self.said(
            format!(
                "deleted the shared group {} in {}",
                args.group.trim(),
                args.project
            ),
            said,
        )
        .await
    }

    #[tool("Set the hostname a project's registry answers at, or give it back the node's own name. Only for an agent of an owner of the project. Taking away a name it has asks the person first. Who may reach it is set_registry_allowlist. Needs control on the project.")]
    async fn set_registry_domain(&self, args: SetRegistryNameRequest) -> Result<String, String> {
        let state = &self.state;
        let said = after_asking(
            &self.request,
            &self.agent,
            "Nothing was changed",
            |confirmed| {
                agent_set_registry_domain::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await?;
        self.said(format!("set where {} is pushed to", args.project), said)
            .await
    }

    #[tool("Choose the nodes a project leaves for the internet through, as the whole list, among those that agreed to be an exit; empty is each copy through the node it runs on. It changes the address every connection of its services arrives from, at once. Only for an agent of an owner of the project. Asks the person to confirm first, saying which services it changes and where each leaves from today. Needs control on the project.")]
    async fn set_project_exits(&self, args: SetProjectExitsRequest) -> Result<String, String> {
        let state = &self.state;
        let said = after_asking(
            &self.request,
            &self.agent,
            "Nothing was changed",
            |confirmed| {
                agent_set_project_exits::run(
                    &state.database,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await?;
        self.said(
            format!("chose the nodes {} leaves through", args.project),
            said,
        )
        .await
    }

    #[tool("Delete a project for good, with its services, their volumes and data, its DNS zones, its shared variables and its tokens. Only for an agent of an owner of the project, and never a project that keeps a managed database or a store. Asks the person to confirm first. Needs control on the project.")]
    async fn delete_project(&self, args: ProjectNamedRequest) -> Result<String, String> {
        let state = &self.state;
        let said = after_asking(
            &self.request,
            &self.agent,
            "Nothing was deleted",
            |confirmed| {
                agent_delete_project::run(
                    &state.database,
                    &state.container,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            },
        )
        .await?;
        self.said(format!("deleted the project {}", args.project), said)
            .await
    }
}
