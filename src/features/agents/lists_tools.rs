//! Who may connect: a service's own list, the lists a project's services
//! share, and the list of its registry.
//!
//! **These were in no tool until 2026-12-25.** They had been put with
//! what makes a way in — tokens, keys, people — and Jorge said they are
//! not that: a list is something he administers, and wants help
//! administering. So an agent holding control writes them, and **what
//! changes whom something lets in asks its person first**, saying whom it
//! lets in now and whom it would. The registry's is an owner's, as it is
//! in the console.
//!
//! Where a project may connect, a bucket made public and the pages that
//! may reach one from a browser are still in no tool.

use std::future::Future;
use std::sync::Arc;

use wabot::prelude::*;
use wabot_feature_mcp::McpRequestContext;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::control_tools::{after_asking, recorded};
use crate::features::agents::make_shared_list_request::MakeSharedListRequest;
use crate::features::agents::set_registry_list_request::SetRegistryListRequest;
use crate::features::agents::set_service_list_request::SetServiceListRequest;
use crate::features::agents::set_shared_list_request::SetSharedListRequest;
use crate::features::agents::shared_list_named_request::SharedListNamedRequest;
use crate::features::agents::take_shared_lists_request::TakeSharedListsRequest;
use crate::features::agents::{
    agent_create_shared_list, agent_delete_shared_list, agent_set_registry_list,
    agent_set_service_list, agent_set_shared_list, agent_take_shared_lists,
};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct ListsTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

impl ListsTools {
    /// What may ask first, written in its person's Activity once done. A
    /// question that is with the person answers with nothing.
    async fn changed_after_asking<Act, Acting>(
        &self,
        what: String,
        nothing: &str,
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
impl ListsTools {
    #[tool("Replace who may connect to a service, a database or a store: its own list, whole. It applies at once, with no deployment. Asks the person to confirm first when it changes whom that is, saying whom it lets in now and whom it would. Needs control on the project.")]
    async fn set_service_allowlist(&self, args: SetServiceListRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            format!(
                "set who may connect to {} in {}",
                args.service, args.project
            ),
            "Nothing was changed",
            |confirmed| {
                agent_set_service_list::run(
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

    #[tool("Choose the shared lists a service takes beside its own, by name, as the whole list. Whoever any of them lets in may connect to it. Asks the person to confirm first when it changes which. Needs control on the project.")]
    async fn set_service_shared_lists(
        &self,
        args: TakeSharedListsRequest,
    ) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            format!(
                "set the shared lists {} takes in {}",
                args.service, args.project
            ),
            "Nothing was changed",
            |confirmed| {
                agent_take_shared_lists::run(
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

    #[tool("Make a shared list of who may connect in a project, for several services to take. It lets nobody in anywhere until a service takes it. Needs control on the project.")]
    async fn create_shared_list(&self, args: MakeSharedListRequest) -> Result<String, String> {
        let said = agent_create_shared_list::run(&self.state.database, &self.agent, &args).await?;
        recorded(
            &self.state,
            &self.agent,
            format!(
                "made the shared list {} in {}",
                args.name.trim(),
                args.project
            ),
        )
        .await;
        Ok(said)
    }

    #[tool("Replace a shared list of who may connect, whole. It applies at once to every service taking it. Asks the person to confirm first when a service takes it and whom it lets in changes. Needs control on the project.")]
    async fn set_shared_list(&self, args: SetSharedListRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            format!(
                "changed the shared list {} in {}",
                args.list.trim(),
                args.project
            ),
            "Nothing was changed",
            |confirmed| {
                agent_set_shared_list::run(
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

    #[tool("Delete a shared list of who may connect. Refused while a service takes it. Asks the person to confirm first. Needs control on the project.")]
    async fn delete_shared_list(&self, args: SharedListNamedRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            format!(
                "deleted the shared list {} in {}",
                args.list.trim(),
                args.project
            ),
            "Nothing was deleted",
            |confirmed| {
                agent_delete_shared_list::run(&state.database, &self.agent, &args, confirmed)
            },
        )
        .await
    }

    #[tool("Replace who may reach a project's registry on the name it was given, whole. Only for an agent of an owner of the project. Nodes of the network are let in whatever it says. Asks the person to confirm first when it changes whom that is. Needs control on the project.")]
    async fn set_registry_allowlist(&self, args: SetRegistryListRequest) -> Result<String, String> {
        let state = &self.state;
        self.changed_after_asking(
            format!("set who may reach the registry of {}", args.project),
            "Nothing was changed",
            |confirmed| {
                agent_set_registry_list::run(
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
