//! What an agent may do to the node itself: the machine, its network and
//! its organisations. **Mounted at the node's own console and at no
//! organisation's**, so there these tools do not exist, as the pages they
//! stand beside do not.

use std::sync::Arc;

use wabot::prelude::*;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_access_asked_response::AgentAccessAskedResponse;
use crate::features::agents::node_seen_response::NodeSeenResponse;
use crate::features::agents::nodes_listed_response::NodesListedResponse;
use crate::features::agents::organisations_listed_response::OrganisationsListedResponse;
use crate::features::agents::people_listed_response::PeopleListedResponse;
use crate::features::agents::request_node_access_request::RequestNodeAccessRequest;
use crate::features::agents::{
    agent_list_nodes, agent_list_organisations, agent_list_people, agent_request_node_access,
    agent_see_the_node,
};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct NodeTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
}

#[tools]
impl NodeTools {
    #[tool("Ask the person you act for to grant you a level on the node itself, which only one of its administrators can: \"queries\" to read the machine, its network, organisations and people, \"control\" to administer them. A project closed to agents stays closed whatever you hold here. They approve it in the console with their passkey, never in the chat, and it ends on its own. Answers with a code to tell them.")]
    async fn request_node_access(
        &self,
        args: RequestNodeAccessRequest,
    ) -> Result<AgentAccessAskedResponse, String> {
        agent_request_node_access::run(&self.state.database, &self.agent, &args).await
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
}
