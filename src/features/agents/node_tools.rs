//! What an agent may do to the node itself: the machine, its network and
//! its organisations. **Mounted at the node's own console and at no
//! organisation's**, so there these tools do not exist, as the pages they
//! stand beside do not.

use std::sync::Arc;

use wabot::prelude::*;
use wabot_feature_mcp::McpRequestContext;

use crate::domain::entities::agent::Agent;
use crate::features::agents::access_tools::sent_to_its_page;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::features::agents::backups_seen_response::BackupsSeenResponse;
use crate::features::agents::node_dns_seen_response::NodeDnsSeenResponse;
use crate::features::agents::node_seen_response::NodeSeenResponse;
use crate::features::agents::nodes_listed_response::NodesListedResponse;
use crate::features::agents::organisations_listed_response::OrganisationsListedResponse;
use crate::features::agents::people_listed_response::PeopleListedResponse;
use crate::features::agents::releases_listed_response::ReleasesListedResponse;
use crate::features::agents::request_node_access_request::RequestNodeAccessRequest;
use crate::features::agents::{
    agent_list_nodes, agent_list_organisations, agent_list_people, agent_list_releases,
    agent_request_node_access, agent_see_backups, agent_see_node_dns, agent_see_the_node,
};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct NodeTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

#[tools]
impl NodeTools {
    #[tool("Ask the person you act for to grant you a level on the node itself, which only one of its administrators can: \"queries\" to read the machine, its network, organisations and people, \"control\" to administer them. A project closed to agents stays closed whatever you hold here. They approve it in the console with their passkey, never in the chat, and it ends on its own. A client that can is asked to open that page for them, and this then waits for their answer and says what it was; otherwise it answers with the page and a code to tell them.")]
    async fn request_node_access(
        &self,
        args: RequestNodeAccessRequest,
    ) -> Result<AgentAccessAskedResponse, String> {
        let asked =
            agent_request_node_access::run(&self.state.database, &self.agent, &args).await?;
        sent_to_its_page(&self.state, &self.agent, &self.request, asked).await
    }

    #[tool("Describe this node: its name and version, the domain its console answers at, what it offers the network, and how many nodes and organisations it knows. Needs queries on the node.")]
    async fn describe_node(&self) -> Result<NodeSeenResponse, String> {
        agent_see_the_node::run(&self.state.database, &self.agent).await
    }

    #[tool("List the nodes of this node's network: which is this one, where each is reached, the version it runs, when it was last heard from and whether it is being drained. Needs queries on the node.")]
    async fn list_nodes(&self) -> Result<NodesListedResponse, String> {
        agent_list_nodes::run(&self.state.database, &self.agent).await
    }

    #[tool("List the organisations this node holds: the domain each console answers at and its ceilings on memory, CPU and disk. Needs queries on the node.")]
    async fn list_organisations(&self) -> Result<OrganisationsListedResponse, String> {
        agent_list_organisations::run(&self.state.database, &self.agent).await
    }

    #[tool("List the people who can sign in to this node and to its organisations, with the role of each. Needs queries on the node.")]
    async fn list_people(&self) -> Result<PeopleListedResponse, String> {
        agent_list_people::run(&self.state.database, &self.agent).await
    }

    #[tool("Describe this node as a name server: whether DNS is on, where it listens, the names it answers as and whether each leads back to it, and the zones it holds that are in no project. A project's zones are read with list_zones. Needs queries on the node.")]
    async fn describe_node_dns(&self) -> Result<NodeDnsSeenResponse, String> {
        agent_see_node_dns::run(&self.state.database, &self.state.container, &self.agent).await
    }

    #[tool("List the releases of wabot-deploy this node could run, with the one it runs, which are newer, which are pre-releases and whether each has a build for this machine. Needs queries on the node.")]
    async fn list_releases(&self) -> Result<ReleasesListedResponse, String> {
        agent_list_releases::run(&self.state.database, &self.state.catalogue, &self.agent).await
    }

    #[tool("Describe this node's own backups: where they go, how often, how long they are kept, and how the last one went. Never the credentials of where they go. Needs queries on the node.")]
    async fn describe_backups(&self) -> Result<BackupsSeenResponse, String> {
        agent_see_backups::run(&self.state.database, &self.agent).await
    }
}
