//! What an agent holding control may change. What cannot be taken back
//! asks the person in front of the agent first, and every one of these
//! is written in its person's Activity: it was done by them, through it.

use std::future::Future;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use wabot::prelude::*;
use wabot_feature_mcp::{Confirmation, McpRequestContext};

use crate::domain::entities::agent::Agent;
use crate::domain::values::account_event::AccountEvent;
use crate::domain::values::secret_recipe::SecretRecipe;
use crate::features::agents::act_on_record_request::ActOnRecordRequest;
use crate::features::agents::act_on_service_request::ActOnServiceRequest;
use crate::features::agents::act_on_zone_request::ActOnZoneRequest;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::deployment_asked_response::DeploymentAskedResponse;
use crate::features::agents::make_service_request::MakeServiceRequest;
use crate::features::agents::make_zone_request::MakeZoneRequest;
use crate::features::agents::put_record_request::PutRecordRequest;
use crate::features::agents::record_named_request::RecordNamedRequest;
use crate::features::agents::service_named_request::ServiceNamedRequest;
use crate::features::agents::set_service_image_request::SetServiceImageRequest;
use crate::features::agents::set_service_variables_request::SetServiceVariablesRequest;
use crate::features::agents::zone_described_response::ZoneDescribedResponse;
use crate::features::agents::zone_named_request::ZoneNamedRequest;
use crate::features::agents::{
    agent_add_record, agent_ask_for_a_secret, agent_check_delegation, agent_create_service,
    agent_create_zone, agent_delete_service, agent_delete_zone, agent_deploy_service,
    agent_remove_record, agent_set_service_image, agent_set_service_variables, agent_stop_service,
};
use crate::infra::accounts::events;
use crate::infra::deploy::jobs::DeployService;
use crate::shell::auth::parse_env;
use crate::shell::state::ConsoleState;

/// Variables as an agent writes them: lines, because a value may hold
/// anything a line can, and a map would need its keys declared.
#[derive(Debug, Deserialize, Serialize, Validate)]
pub struct SetVariablesArgs {
    #[description("The project's slug, as whoami lists it.")]
    #[min_length(1)]
    pub project: String,
    #[description("The service's slug, as list_services gives it.")]
    #[min_length(1)]
    pub service: String,
    #[description("Variables to set, each as one KEY=value string. A value you were not given is not yours to invent: generate makes one nobody has yet, and secret_form is for one a person holds.")]
    pub set: Option<Vec<String>>,
    #[description("Variables whose value the node makes at random and you never see, each as one KEY=method string, such as JWT_SECRET=hex. The methods: hex (32 random bytes as 64 hex characters), base64 (32 random bytes, 44 characters), base64url (32 random bytes, 43 characters safe in a URL), password (32 letters and digits) and uuid; hex, base64 and base64url take a number of bytes and password a number of characters, 16 to 128, as in hex:64. And the private keys ed25519, ec-p256 and ec-p384, PKCS#8 as openssl genpkey writes them: a variable is one line, so a key is its PEM in base64, or its PEM with \\n where each line ends when asked as ed25519:escaped, and its public half comes back in the answer. A variable that is already set gets a new value in place of the one it had.")]
    pub generate: Option<Vec<String>>,
    #[description("Names of variables to remove.")]
    pub unset: Option<Vec<String>>,
}

#[injectable]
pub struct ControlTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

/// What became of a question put to the person: go on, or the answer the
/// call ends with.
pub(crate) enum Answered {
    Yes,
    Ended(Result<String, String>),
}

pub(crate) fn answered(
    request: &McpRequestContext,
    agent: &Agent,
    question: &str,
    nothing: &str,
) -> Answered {
    match request.confirm(question) {
        Confirmation::Accepted => Answered::Yes,
        Confirmation::Asked => Answered::Ended(Ok(String::new())),
        Confirmation::Declined => Answered::Ended(Err(format!("{nothing}: the person said no."))),
        Confirmation::Unsupported => Answered::Ended(Err(format!(
            "{nothing}: this client cannot put a question in front of its person, and this is \
             not done without one. It is done in the console, at {}.",
            agent.connection.issuer
        ))),
    }
}

/// Written in its person's Activity: it was done by them, through it.
pub(crate) async fn recorded(state: &ConsoleState, agent: &Agent, what: String) {
    events::note(
        &state.database,
        &agent.account.id,
        AccountEvent::AgentActed,
        &format!("{} · {what}", agent.connection.client_name),
        agent.connection.last_address.as_deref(),
        true,
    )
    .await;
}

/// Run what may have to be asked first: once to learn whether there is a
/// question, and again once the person said yes. `None` is a question
/// that is with the person, and nothing done yet.
pub(crate) async fn after_asking<Act, Acting, Did>(
    request: &McpRequestContext,
    agent: &Agent,
    nothing: &str,
    act: Act,
) -> Result<Option<Did>, String>
where
    Act: Fn(bool) -> Acting,
    Acting: Future<Output = Result<AgentActedResponse<Did>, String>>,
{
    match act(false).await? {
        AgentActedResponse::Done(did) => return Ok(Some(did)),
        AgentActedResponse::Ask(question) => match answered(request, agent, &question, nothing) {
            Answered::Yes => {}
            Answered::Ended(Ok(_)) => return Ok(None),
            Answered::Ended(Err(why)) => return Err(why),
        },
    }
    match act(true).await? {
        AgentActedResponse::Done(did) => Ok(Some(did)),
        AgentActedResponse::Ask(_) => Err(format!("{nothing}.")),
    }
}

/// Queue what a use case allowed. Here because a deployment outlives the
/// call, and the queue is the console's.
/// The agent's `KEY=method` lines, read as a variable's lines are so
/// that a name is refused for the same reasons in both.
pub(crate) fn recipes(lines: Option<Vec<String>>) -> Result<Vec<(String, SecretRecipe)>, String> {
    parse_env(&lines.unwrap_or_default().join("\n"))?
        .into_iter()
        .map(|(name, method)| Ok((name, SecretRecipe::parse(&method)?)))
        .collect()
}

pub(crate) fn made_as(generate: &[(String, SecretRecipe)]) -> String {
    generate
        .iter()
        .map(|(name, recipe)| format!("{name} ({})", recipe.as_written()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) async fn deployed(state: &ConsoleState, asked: DeploymentAskedResponse) -> String {
    if asked.service_id.is_empty() {
        return asked.say;
    }
    let command = match asked.afresh {
        true => DeployService::afresh(&asked.service_id),
        false => DeployService::new(&asked.service_id, asked.release_id.as_deref()),
    };
    match wabot::async_jobs::run_command(&state.container, &command).await {
        Ok(_) => asked.say,
        Err(error) => {
            tracing::error!(service = %asked.service_id, %error, "could not queue a deployment");
            format!(
                "{} But the deployment could not be queued: call deploy_service.",
                asked.say
            )
        }
    }
}

impl ControlTools {
    fn answered(&self, question: &str, nothing: &str) -> Answered {
        answered(&self.request, &self.agent, question, nothing)
    }

    async fn recorded(&self, what: String) {
        recorded(&self.state, &self.agent, what).await;
    }

    async fn deployed(&self, asked: DeploymentAskedResponse) -> String {
        deployed(&self.state, asked).await
    }
}

#[tools]
impl ControlTools {
    #[tool("Deploy a service again: start its copies afresh from its image and settings. Needs control on the project.")]
    async fn deploy_service(&self, args: ServiceNamedRequest) -> Result<String, String> {
        let asked = agent_deploy_service::run(&self.state.database, &self.agent, &args).await?;
        self.recorded(format!("deployed {} in {}", args.service, args.project))
            .await;
        Ok(self.deployed(asked).await)
    }

    #[tool("Stop a service: every copy of it. Asks the person to confirm first. Needs control on the project.")]
    async fn stop_service(&self, args: ServiceNamedRequest) -> Result<String, String> {
        let mut asked = ActOnServiceRequest {
            project: args.project.clone(),
            service: args.service.clone(),
            confirmed: false,
        };
        let (database, deployer) = (&self.state.database, &self.state.deployer);
        if let AgentActedResponse::Ask(question) =
            agent_stop_service::run(database, deployer, &self.agent, &asked).await?
        {
            if let Answered::Ended(ended) = self.answered(&question, "Nothing was stopped") {
                return ended;
            }
        }
        asked.confirmed = true;
        match agent_stop_service::run(database, deployer, &self.agent, &asked).await? {
            AgentActedResponse::Done(said) => {
                self.recorded(format!("stopped {} in {}", args.service, args.project))
                    .await;
                Ok(said)
            }
            AgentActedResponse::Ask(_) => Err("Nothing was stopped.".into()),
        }
    }

    #[tool("Delete a service for good, with its volumes and their data. Asks the person to confirm first. Not for a managed database or a store. Needs control on the project.")]
    async fn delete_service(&self, args: ServiceNamedRequest) -> Result<String, String> {
        let mut asked = ActOnServiceRequest {
            project: args.project.clone(),
            service: args.service.clone(),
            confirmed: false,
        };
        let (database, deployer) = (&self.state.database, &self.state.deployer);
        if let AgentActedResponse::Ask(question) =
            agent_delete_service::run(database, deployer, &self.agent, &asked).await?
        {
            if let Answered::Ended(ended) = self.answered(&question, "Nothing was deleted") {
                return ended;
            }
        }
        asked.confirmed = true;
        match agent_delete_service::run(database, deployer, &self.agent, &asked).await? {
            AgentActedResponse::Done(said) => {
                self.recorded(format!("deleted {} in {}", args.service, args.project))
                    .await;
                Ok(said)
            }
            AgentActedResponse::Ask(_) => Err("Nothing was deleted.".into()),
        }
    }

    #[tool("Set or remove environment variables of a service, or have the node make a random value for one that you never see, then deploy it with them. Values go in and never come out: nothing reads one back. Needs control on the project.")]
    async fn set_variables(&self, args: SetVariablesArgs) -> Result<String, String> {
        let set = parse_env(&args.set.unwrap_or_default().join("\n"))?;
        let names: Vec<String> = set.iter().map(|(name, _)| name.clone()).collect();
        let generate = recipes(args.generate)?;
        let made = made_as(&generate);
        let asked = SetServiceVariablesRequest {
            project: args.project.clone(),
            service: args.service.clone(),
            set,
            generate,
            unset: args.unset.unwrap_or_default(),
        };
        let applied =
            agent_set_service_variables::run(&self.state.database, &self.agent, &asked).await?;
        let mut changed = Vec::new();
        if !names.is_empty() {
            changed.push(format!("set {}", names.join(", ")));
        }
        if !made.is_empty() {
            changed.push(format!("had the node make {made}"));
        }
        if !asked.unset.is_empty() {
            changed.push(format!("removed {}", asked.unset.join(", ")));
        }
        self.recorded(format!(
            "changed variables of {} in {}: {}",
            args.service,
            args.project,
            changed.join("; ")
        ))
        .await;
        Ok(self.deployed(applied).await)
    }

    #[tool("Change the image a service runs, then deploy it. Needs control on the project.")]
    async fn set_image(&self, args: SetServiceImageRequest) -> Result<String, String> {
        let asked = agent_set_service_image::run(&self.state.database, &self.agent, &args).await?;
        self.recorded(format!(
            "set the image of {} in {}",
            args.service, args.project
        ))
        .await;
        Ok(self.deployed(asked).await)
    }

    #[tool("Make a new service in a project, on this node or the one named, with the smallest ceilings and closed to everybody. add_port gives it ports and names, and set_service_allowlist says who may connect to them. Needs control on the project.")]
    async fn create_service(&self, args: MakeServiceRequest) -> Result<String, String> {
        let made = agent_create_service::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        self.recorded(format!("made {} in {}", args.name, args.project))
            .await;
        Ok(self.deployed(made).await)
    }

    #[tool("For a secret a person holds and you must not see: answers with where they type it in the console, so it never crosses the chat. One nobody has yet is made by the node, with generate in set_variables. Needs control on the project.")]
    async fn secret_form(&self, args: ServiceNamedRequest) -> Result<String, String> {
        agent_ask_for_a_secret::run(&self.state.database, &self.agent, &args).await
    }

    #[tool("Make a DNS zone for a domain in a project. Nobody is sent to it until the domain's registrar lists the zone's name servers. Needs control on the project.")]
    async fn create_zone(&self, args: MakeZoneRequest) -> Result<String, String> {
        let made = agent_create_zone::run(
            &self.state.database,
            &self.state.container,
            &self.agent,
            &args,
        )
        .await?;
        self.recorded(format!("made the zone {} in {}", made.zone, args.project))
            .await;
        Ok(made.say)
    }

    #[tool("Add a record to a DNS zone. A record is replaced by removing it and adding the new one. Needs control on the project.")]
    async fn add_record(&self, args: PutRecordRequest) -> Result<String, String> {
        let added = agent_add_record::run(
            &self.state.database,
            &self.state.container,
            &self.agent,
            &args,
        )
        .await?;
        self.recorded(format!("added {} in {}", added.record, args.project))
            .await;
        Ok(added.say)
    }

    #[tool("Remove one record from a DNS zone, by the id describe_zone gives it. Asks the person to confirm first. Needs control on the project.")]
    async fn remove_record(&self, args: RecordNamedRequest) -> Result<String, String> {
        let mut asked = ActOnRecordRequest {
            project: args.project.clone(),
            zone: args.zone.clone(),
            record: args.record.clone(),
            confirmed: false,
        };
        let (database, container) = (&self.state.database, &self.state.container);
        if let AgentActedResponse::Ask(question) =
            agent_remove_record::run(database, container, &self.agent, &asked).await?
        {
            if let Answered::Ended(ended) = self.answered(&question, "Nothing was removed") {
                return ended;
            }
        }
        asked.confirmed = true;
        match agent_remove_record::run(database, container, &self.agent, &asked).await? {
            AgentActedResponse::Done(removed) => {
                self.recorded(format!("removed {} in {}", removed.record, args.project))
                    .await;
                Ok(removed.say)
            }
            AgentActedResponse::Ask(_) => Err("Nothing was removed.".into()),
        }
    }

    #[tool("Delete a DNS zone with every record in it. Asks the person to confirm first. Needs control on the project.")]
    async fn delete_zone(&self, args: ZoneNamedRequest) -> Result<String, String> {
        let mut asked = ActOnZoneRequest {
            project: args.project.clone(),
            zone: args.zone.clone(),
            confirmed: false,
        };
        let (database, container) = (&self.state.database, &self.state.container);
        if let AgentActedResponse::Ask(question) =
            agent_delete_zone::run(database, container, &self.agent, &asked).await?
        {
            if let Answered::Ended(ended) = self.answered(&question, "Nothing was deleted") {
                return ended;
            }
        }
        asked.confirmed = true;
        match agent_delete_zone::run(database, container, &self.agent, &asked).await? {
            AgentActedResponse::Done(deleted) => {
                self.recorded(format!(
                    "deleted the zone {} in {}",
                    deleted.zone, args.project
                ))
                .await;
                Ok(deleted.say)
            }
            AgentActedResponse::Ask(_) => Err("Nothing was deleted.".into()),
        }
    }

    #[tool("Ask a domain's registrar side which name servers it lists for a zone, and answer with the zone as it reads then. Needs control on the project.")]
    async fn check_delegation(
        &self,
        args: ZoneNamedRequest,
    ) -> Result<ZoneDescribedResponse, String> {
        agent_check_delegation::run(&self.state.database, &self.agent, &args).await
    }
}
