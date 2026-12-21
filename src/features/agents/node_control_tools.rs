//! What an agent holding control of the node may change: the machine's
//! settings, its network and its organisations. Mounted at the node's own
//! console only.
//!
//! **What reaches everything that runs here asks first**, and its
//! question says so: a drain, a capability turned off, a name changed
//! move or stop what every project keeps on the machine, the ones an
//! agent cannot see included. Each is written in its person's Activity.

use std::future::Future;
use std::sync::Arc;

use wabot::prelude::*;
use wabot_feature_mcp::McpRequestContext;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::ask_node_request::AskNodeRequest;
use crate::features::agents::control_tools::{answered, recorded, Answered};
use crate::features::agents::keep_images_request::KeepImagesRequest;
use crate::features::agents::make_organisation_request::MakeOrganisationRequest;
use crate::features::agents::node_named_request::NodeNamedRequest;
use crate::features::agents::organisation_named_request::OrganisationNamedRequest;
use crate::features::agents::set_node_capabilities_request::SetNodeCapabilitiesRequest;
use crate::features::agents::set_node_domain_request::SetNodeDomainRequest;
use crate::features::agents::set_node_grants_request::SetNodeGrantsRequest;
use crate::features::agents::set_node_lists_request::SetNodeListsRequest;
use crate::features::agents::set_node_reserves_request::SetNodeReservesRequest;
use crate::features::agents::set_organisation_domain_request::SetOrganisationDomainRequest;
use crate::features::agents::set_organisation_list_request::SetOrganisationListRequest;
use crate::features::agents::set_organisation_quota_request::SetOrganisationQuotaRequest;
use crate::features::agents::set_wanted_version_request::SetWantedVersionRequest;
use crate::features::agents::switch_request::SwitchRequest;
use crate::features::agents::{
    agent_ask_node, agent_create_organisation, agent_delete_organisation, agent_drain_node,
    agent_forget_node, agent_keep_images, agent_return_node_to_service, agent_set_node_acme,
    agent_set_node_buckets, agent_set_node_capabilities, agent_set_node_domain,
    agent_set_node_grants, agent_set_node_lists, agent_set_node_reserves,
    agent_set_organisation_domain, agent_set_organisation_list, agent_set_organisation_quota,
    agent_set_wanted_version,
};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct NodeControlTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

impl NodeControlTools {
    /// Run what may have to be asked first: once to learn whether there
    /// is a question, and again once the person said yes. `None` is a
    /// question that is with the person, and nothing done yet.
    async fn after_asking<Act, Acting>(
        &self,
        nothing: &str,
        act: Act,
    ) -> Result<Option<String>, String>
    where
        Act: Fn(bool) -> Acting,
        Acting: Future<Output = Result<AgentActedResponse<String>, String>>,
    {
        match act(false).await? {
            AgentActedResponse::Done(said) => return Ok(Some(said)),
            AgentActedResponse::Ask(question) => {
                match answered(&self.request, &self.agent, &question, nothing) {
                    Answered::Yes => {}
                    Answered::Ended(Ok(_)) => return Ok(None),
                    Answered::Ended(Err(why)) => return Err(why),
                }
            }
        }
        match act(true).await? {
            AgentActedResponse::Done(said) => Ok(Some(said)),
            AgentActedResponse::Ask(_) => Err(format!("{nothing}.")),
        }
    }

    /// The answer of a call, written in Activity when something was done.
    async fn done(&self, what: String, said: Option<String>) -> Result<String, String> {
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
impl NodeControlTools {
    #[tool("Set how much memory and CPU this node keeps back from its services. Both at once: what is left out is lifted. Refused when it is less than the node itself uses or leaves less than is already promised. Needs control on the node.")]
    async fn set_node_reserves(&self, args: SetNodeReservesRequest) -> Result<String, String> {
        let said = agent_set_node_reserves::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        self.done("set this node's reserves".into(), Some(said))
            .await
    }

    #[tool("Set how many images each service on this node keeps; what is over that is collected at once. Needs control on the node.")]
    async fn set_images_kept(&self, args: KeepImagesRequest) -> Result<String, String> {
        let said = agent_keep_images::run(&self.state.database, &self.agent, &args).await?;
        self.done("set how many images this node keeps".into(), Some(said))
            .await
    }

    #[tool("Set what this node offers the network's other nodes, as the whole list, and whether projects are made here. Turning something off asks the person first: it stops for everything that runs on the node. Needs control on the node.")]
    async fn set_node_capabilities(
        &self,
        args: SetNodeCapabilitiesRequest,
    ) -> Result<String, String> {
        let state = &self.state;
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_node_capabilities::run(
                    &state.database,
                    &state.config,
                    &state.deployer,
                    &state.container,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done(
            format!("set what this node offers: {}", args.provides.join(", ")),
            said,
        )
        .await
    }

    #[tool("Turn on or off whether this node runs stores of buckets. Off, running stores keep running and none can be started. Needs control on the node.")]
    async fn set_node_buckets(&self, args: SwitchRequest) -> Result<String, String> {
        let said = agent_set_node_buckets::run(&self.state.database, &self.agent, &args).await?;
        self.done(
            format!(
                "turned this node's stores of buckets {}",
                on_or_off(args.on)
            ),
            Some(said),
        )
        .await
    }

    #[tool("Turn on or off whether this node orders its certificates from a public authority. Turning it on asks the person first. Needs control on the node.")]
    async fn set_node_acme(&self, args: SwitchRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_node_acme::run(&self.state.database, &self.agent, &args, confirmed)
            })
            .await?;
        self.done(
            format!(
                "turned this node's certificate orders {}",
                on_or_off(args.on)
            ),
            said,
        )
        .await
    }

    #[tool("Change the name this node's console answers at. Asks the person first: its registry and every service name under it move with it, and passkeys and agents made at the old name stop working there. Needs control on the node.")]
    async fn set_node_domain(&self, args: SetNodeDomainRequest) -> Result<String, String> {
        let state = &self.state;
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_node_domain::run(
                    &state.database,
                    &state.config,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done(
            format!("changed this node's name to {}", args.domain.trim()),
            said,
        )
        .await
    }

    #[tool("Replace who may reach this node's console, its registry and SSH: the three lists at once. Asks the person first, and refuses a console list that would shut out the address you call from. Needs control on the node.")]
    async fn set_node_allowlists(&self, args: SetNodeListsRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_node_lists::run(
                    &self.state.database,
                    &self.state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done("replaced who may reach this node".into(), said)
            .await
    }

    #[tool("Set what this node agrees to do for another node of the network, as the whole list. Taking something back asks the person first. Needs control on the node.")]
    async fn set_node_grants(&self, args: SetNodeGrantsRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_node_grants::run(&self.state.database, &self.agent, &args, confirmed)
            })
            .await?;
        self.done(
            format!(
                "set what this node does for {}: {}",
                args.node,
                args.agreed.join(", ")
            ),
            said,
        )
        .await
    }

    #[tool("Drain a node: move every copy it runs to other nodes and place nothing new on it. Asks the person first: it moves what every project keeps there. Needs control on the node.")]
    async fn drain_node(&self, args: NodeNamedRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was drained", |confirmed| {
                agent_drain_node::run(
                    &self.state.database,
                    &self.state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done(format!("drained node {}", args.node), said).await
    }

    #[tool("Put a draining node back in service, so copies may be placed on it again. Needs control on the node.")]
    async fn return_node_to_service(&self, args: NodeNamedRequest) -> Result<String, String> {
        let said = agent_return_node_to_service::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        self.done(
            format!("put node {} back in service", args.node),
            Some(said),
        )
        .await
    }

    #[tool("Forget a node of the network: nothing more is sent to it or taken from it. Asks the person first; it comes back only by joining again. Needs control on the node.")]
    async fn forget_node(&self, args: NodeNamedRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was forgotten", |confirmed| {
                agent_forget_node::run(&self.state.database, &self.agent, &args, confirmed)
            })
            .await?;
        self.done(format!("forgot node {}", args.node), said).await
    }

    #[tool("Ask a node of the network to be on a release, or stop asking. Naming a release asks the person first: that node installs it and restarts itself. Needs control on the node.")]
    async fn set_wanted_version(&self, args: SetWantedVersionRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was asked of it", |confirmed| {
                agent_set_wanted_version::run(&self.state.database, &self.agent, &args, confirmed)
            })
            .await?;
        self.done(
            format!(
                "asked node {} to be on {}",
                args.node,
                args.version
                    .as_deref()
                    .unwrap_or("no release in particular")
            ),
            said,
        )
        .await
    }

    #[tool("Ask a node of the network, once, to restart its wabot-deploy service or to take a backup now. A restart asks the person first. Needs control on the node.")]
    async fn ask_node(&self, args: AskNodeRequest) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was asked of it", |confirmed| {
                agent_ask_node::run(&self.state.database, &self.agent, &args, confirmed)
            })
            .await?;
        let what = match args.action.as_str() {
            "restart" => "restart",
            _ => "take a backup",
        };
        self.done(format!("asked node {} to {what}", args.node), said)
            .await
    }

    #[tool("Make an organisation on this node. It is born with no ceilings, no console of its own and nobody in it: its first owner is invited by a person in the console. Needs control on the node.")]
    async fn create_organisation(&self, args: MakeOrganisationRequest) -> Result<String, String> {
        let said = agent_create_organisation::run(&self.state.database, &self.agent, &args).await?;
        self.done(
            format!("made the organisation {}", args.name.trim()),
            Some(said),
        )
        .await
    }

    #[tool("Delete an organisation that holds no project, with its console and its people's accounts. Asks the person first. One that holds a project is deleted in the console. Needs control on the node.")]
    async fn delete_organisation(&self, args: OrganisationNamedRequest) -> Result<String, String> {
        let state = &self.state;
        let said = self
            .after_asking("Nothing was deleted", |confirmed| {
                agent_delete_organisation::run(
                    &state.database,
                    &state.container,
                    &state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done(
            format!("deleted the organisation {}", args.organisation),
            said,
        )
        .await
    }

    #[tool("Set the most memory and CPU an organisation's services may be promised. Both at once: what is left out has no ceiling. Needs control on the node.")]
    async fn set_organisation_quota(
        &self,
        args: SetOrganisationQuotaRequest,
    ) -> Result<String, String> {
        let said =
            agent_set_organisation_quota::run(&self.state.database, &self.agent, &args).await?;
        self.done(
            format!("set the ceilings of organisation {}", args.organisation),
            Some(said),
        )
        .await
    }

    #[tool("Change the name an organisation's console answers at. Asks the person first: every service name under it moves with it, and its people's passkeys and agents made at the old name stop working there. Needs control on the node.")]
    async fn set_organisation_domain(
        &self,
        args: SetOrganisationDomainRequest,
    ) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_organisation_domain::run(
                    &self.state.database,
                    &self.state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done(
            format!(
                "changed the name of organisation {} to {}",
                args.organisation,
                args.domain.trim()
            ),
            said,
        )
        .await
    }

    #[tool("Replace who may reach an organisation's console. Asks the person first: an empty list shuts everybody out of it. Needs control on the node.")]
    async fn set_organisation_allowlist(
        &self,
        args: SetOrganisationListRequest,
    ) -> Result<String, String> {
        let said = self
            .after_asking("Nothing was changed", |confirmed| {
                agent_set_organisation_list::run(
                    &self.state.database,
                    &self.state.deployer,
                    &self.agent,
                    &args,
                    confirmed,
                )
            })
            .await?;
        self.done(
            format!(
                "replaced who may reach the console of organisation {}",
                args.organisation
            ),
            said,
        )
        .await
    }
}

fn on_or_off(on: bool) -> &'static str {
    match on {
        true => "on",
        false => "off",
    }
}
