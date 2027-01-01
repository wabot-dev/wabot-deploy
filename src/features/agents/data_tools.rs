//! What a project keeps: managed databases, and stores of buckets. Each
//! needs control on the project.
//!
//! **A password, a key and who may connect are in none of these.** A
//! database or a store an agent makes is closed to everybody; its
//! credentials are read by a person in the console, and a key to a
//! bucket is minted there — but for the user or the key `connect_service`
//! has the node make for a service of the same project, which no answer
//! holds either (`docs/connections.md`). Nothing here deletes data: a restore makes a
//! copy beside the original, and a bucket is deleted only empty.

use std::future::Future;
use std::sync::Arc;

use wabot::prelude::*;
use wabot_feature_mcp::McpRequestContext;

use crate::domain::entities::agent::Agent;
use crate::features::agents::agent_acted_response::AgentActedResponse;
use crate::features::agents::bucket_named_request::BucketNamedRequest;
use crate::features::agents::control_tools::{after_asking, deployed, recorded};
use crate::features::agents::make_bucket_request::MakeBucketRequest;
use crate::features::agents::make_database_request::MakeDatabaseRequest;
use crate::features::agents::make_store_request::MakeStoreRequest;
use crate::features::agents::name_database_request::NameDatabaseRequest;
use crate::features::agents::publish_database_request::PublishDatabaseRequest;
use crate::features::agents::restore_copy_request::RestoreCopyRequest;
use crate::features::agents::set_bucket_limits_request::SetBucketLimitsRequest;
use crate::features::agents::sign_database_request::SignDatabaseRequest;
use crate::features::agents::{
    agent_create_bucket, agent_create_database, agent_create_store, agent_delete_bucket,
    agent_name_database, agent_publish_database, agent_restore_copy, agent_set_bucket_limits,
    agent_set_database_certificate,
};
use crate::shell::state::ConsoleState;

#[injectable]
pub struct DataTools {
    state: Arc<ConsoleState>,
    agent: Arc<Agent>,
    request: Arc<McpRequestContext>,
}

impl DataTools {
    async fn said(&self, what: String, said: String) -> String {
        recorded(&self.state, &self.agent, what).await;
        said
    }

    /// What may ask first: a question that is with the person answers
    /// with nothing, and nothing was done.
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
            Some(said) => Ok(self.said(what, said).await),
            None => Ok(String::new()),
        }
    }
}

#[tools]
impl DataTools {
    #[tool("Make a managed database in a project: PostgreSQL, MySQL or Valkey, closed to everybody and not published, then deploy it. set_service_allowlist says who may connect to it. Its address, user and password are in no answer: a person reads them in the console, and connect_service gives a service of the project a user of its own on it. Needs control on the project.")]
    async fn create_database(&self, args: MakeDatabaseRequest) -> Result<String, String> {
        let made = agent_create_database::run(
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
                "made the {} database {} in {}",
                args.engine,
                args.name.trim(),
                args.project
            ),
        )
        .await;
        Ok(deployed(&self.state, made).await)
    }

    #[tool("Set the hostname a managed database is reached at; its certificate is issued again for it. Replacing a name it has asks the person first. Needs control on the project.")]
    async fn name_database(&self, args: NameDatabaseRequest) -> Result<String, String> {
        let state = &self.state;
        let said = self
            .said_after_asking(
                "Nothing was changed",
                format!(
                    "named the database {} in {} {}",
                    args.service,
                    args.project,
                    args.hostname.trim()
                ),
                |confirmed| {
                    agent_name_database::run(
                        &state.database,
                        &state.deployer,
                        &self.agent,
                        &args,
                        confirmed,
                    )
                },
            )
            .await?;
        self.state.certificates.now();
        Ok(said)
    }

    #[tool("Publish a managed database's primary on a TCP port of the node, or take it back, then deploy it if it is running. Who may connect is its list, which set_service_allowlist writes: publishing one whose list already lets somebody in asks the person first, and so does taking one back. Needs control on the project.")]
    async fn publish_database(&self, args: PublishDatabaseRequest) -> Result<String, String> {
        let state = &self.state;
        let asked = after_asking(
            &self.request,
            &self.agent,
            "Nothing was changed",
            |confirmed| agent_publish_database::run(&state.database, &self.agent, &args, confirmed),
        )
        .await?;
        let Some(asked) = asked else {
            return Ok(String::new());
        };
        recorded(
            &self.state,
            &self.agent,
            format!(
                "{} the database {} in {}",
                match args.published {
                    true => "published",
                    false => "took back",
                },
                args.service,
                args.project
            ),
        )
        .await;
        Ok(deployed(&self.state, asked).await)
    }

    #[tool("Choose who signs a managed database's certificate: this node, or a public authority, which needs its names to resolve here. Changing it asks the person first. A certificate read from files is set in the console. Needs control on the project.")]
    async fn set_database_certificate(&self, args: SignDatabaseRequest) -> Result<String, String> {
        let state = &self.state;
        let said = self
            .said_after_asking(
                "Nothing was changed",
                format!(
                    "chose who signs the certificate of {} in {}",
                    args.service, args.project
                ),
                |confirmed| {
                    agent_set_database_certificate::run(
                        &state.database,
                        &self.agent,
                        &args,
                        confirmed,
                    )
                },
            )
            .await?;
        self.state.certificates.now();
        Ok(said)
    }

    #[tool("Bring a managed database or a store of buckets back from a backup, into a copy beside it: a new service, and the original goes on untouched. A PostgreSQL database that keeps its log reaches any moment in it. Needs control on the project.")]
    async fn restore_copy(&self, args: RestoreCopyRequest) -> Result<String, String> {
        let restored = agent_restore_copy::run(
            &self.state.database,
            &self.state.config,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        recorded(
            &self.state,
            &self.agent,
            format!("restored {} in {} into a copy", args.service, args.project),
        )
        .await;
        Ok(deployed(&self.state, restored).await)
    }

    #[tool("Make a store of buckets in a project, closed to everybody, then deploy it. Refused on a node that does not run stores. set_service_allowlist says who may connect to it; connect_service gives a service of the project a key of its own to a bucket, and any other key is a person's, in the console. Needs control on the project.")]
    async fn create_store(&self, args: MakeStoreRequest) -> Result<String, String> {
        let made = agent_create_store::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        recorded(
            &self.state,
            &self.agent,
            format!("made the store {} in {}", args.name.trim(), args.project),
        )
        .await;
        Ok(deployed(&self.state, made).await)
    }

    #[tool("Make a bucket in a store: private, with a most it may hold, and no key. connect_service gives a service of the project a key of its own to it; any other key, and making it public, are a person's, in the console. Needs control on the project.")]
    async fn create_bucket(&self, args: MakeBucketRequest) -> Result<String, String> {
        let said = agent_create_bucket::run(
            &self.state.database,
            &self.state.deployer,
            &self.agent,
            &args,
        )
        .await?;
        Ok(self
            .said(
                format!(
                    "made the bucket {} in {} of {}",
                    args.name.trim(),
                    args.store,
                    args.project
                ),
                said,
            )
            .await)
    }

    #[tool("Set the most a bucket may hold and how long it keeps things. What is left out stays as it is. A shorter life asks the person first: the store deletes what is already older. Needs control on the project.")]
    async fn set_bucket_limits(&self, args: SetBucketLimitsRequest) -> Result<String, String> {
        let state = &self.state;
        self.said_after_asking(
            "Nothing was changed",
            format!(
                "set the limits of the bucket {} in {} of {}",
                args.bucket.trim(),
                args.store,
                args.project
            ),
            |confirmed| {
                agent_set_bucket_limits::run(&state.database, &self.agent, &args, confirmed)
            },
        )
        .await
    }

    #[tool("Delete a bucket with its settings and its keys. Refused unless it is empty: nothing here deletes an object. Asks the person to confirm first. Needs control on the project.")]
    async fn delete_bucket(&self, args: BucketNamedRequest) -> Result<String, String> {
        let state = &self.state;
        self.said_after_asking(
            "Nothing was deleted",
            format!(
                "deleted the bucket {} in {} of {}",
                args.bucket.trim(),
                args.store,
                args.project
            ),
            |confirmed| {
                agent_delete_bucket::run(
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
