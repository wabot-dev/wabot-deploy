//! What an agent can reach, which is the one place that answers it.
//!
//! An agent is somebody's, so its frontier starts as that person's and is
//! narrowed twice: by what the project lets any agent hold, and by what
//! the person granted this one. Every tool asks here and nowhere else.

use wabot::sqlite::SqliteDatabase;

use crate::domain::authz::agent as authz;
use crate::domain::authz::node_user;
use crate::domain::entities::account::Account;
use crate::domain::entities::agent::Agent;
use crate::domain::entities::project::Project;
use crate::domain::errors::PlatformResult;
use crate::domain::values::agents_level::AgentLevel;
use crate::infra::agents::{door, grants};
use crate::infra::repositories::{access, projects};

/// A project an agent can name, and how much of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reach {
    pub project: Project,
    /// The most a person could grant this agent here.
    pub could: AgentLevel,
    /// What it holds now. `None` is nothing yet: it may ask.
    pub held: Option<AgentLevel>,
}

/// The project this agent may name under that slug.
///
/// `None` covers "no such project", "not its person's" and "closed to
/// agents" alike. A closed project is not something an agent is refused
/// at: it is something an agent cannot tell from one that is not there,
/// so its name is never sent to a model's provider by asking.
pub async fn find(
    database: &SqliteDatabase,
    agent: &Agent,
    slug: &str,
) -> PlatformResult<Option<Reach>> {
    let Some((project, person)) = access::find_project(database, &agent.account, slug).await?
    else {
        return Ok(None);
    };
    reach(database, agent, project, person).await
}

async fn reach(
    database: &SqliteDatabase,
    agent: &Agent,
    project: Project,
    person: crate::domain::values::roles::Access,
) -> PlatformResult<Option<Reach>> {
    // A project that arrived on an errand is administered from the node
    // that sent it, and that is where an agent connects for it.
    if !project.is_ours() {
        return Ok(None);
    }
    let ceiling = projects::agents_ceiling(database, &project.id).await?;
    let Some(could) = authz::could_hold(ceiling, person) else {
        return Ok(None);
    };
    let granted = grants::given(database, &agent.connection.id, Some(&project.id)).await?;
    Ok(Some(Reach {
        held: authz::holds(ceiling, person, granted),
        could,
        project,
    }))
}

/// How much of the node itself an agent may hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeReach {
    /// The most a person could grant this agent on the node.
    pub could: AgentLevel,
    /// What it holds now. `None` is nothing yet: it may ask.
    pub held: Option<AgentLevel>,
}

/// What this agent may hold on the node itself. `None` when the node is
/// closed to agents, and for anybody's agent but an administrator's: the
/// machine is in nobody else's frontier, so it is in no agent of theirs'.
pub async fn node(database: &SqliteDatabase, agent: &Agent) -> PlatformResult<Option<NodeReach>> {
    let manages = manages(&agent.account);
    let ceiling = door::node_ceiling(database).await;
    let Some(could) = authz::could_hold_on_the_node(ceiling, manages) else {
        return Ok(None);
    };
    let granted = grants::given(database, &agent.connection.id, None).await?;
    Ok(Some(NodeReach {
        held: authz::holds_on_the_node(ceiling, manages, granted),
        could,
    }))
}

fn manages(account: &Account) -> bool {
    node_user::belongs_here(account) && node_user::manages_the_machine(account)
}

/// The most an agent of `account` could hold on what a grant names: a
/// project, or the node itself when it names none. Asked again when a
/// request is answered and when what was given is taken back, because the
/// ceiling and the person's own standing may both have moved since.
pub async fn most(
    database: &SqliteDatabase,
    account: &Account,
    project_id: Option<&str>,
) -> PlatformResult<Option<AgentLevel>> {
    match project_id {
        Some(project_id) => {
            let person = access::of(database, account, project_id).await?;
            let ceiling = projects::agents_ceiling(database, project_id).await?;
            Ok(authz::could_hold(ceiling, person))
        }
        None => Ok(authz::could_hold_on_the_node(
            door::node_ceiling(database).await,
            manages(account),
        )),
    }
}

/// Whether `account` may take back what somebody's agent holds there: an
/// owner of the project, or an administrator of the node.
pub async fn decides(
    database: &SqliteDatabase,
    account: &Account,
    project_id: Option<&str>,
) -> PlatformResult<bool> {
    match project_id {
        Some(project_id) => Ok(access::of(database, account, project_id)
            .await?
            .may_administer()),
        None => Ok(manages(account)),
    }
}

/// Every project this agent may name.
pub async fn all(database: &SqliteDatabase, agent: &Agent) -> PlatformResult<Vec<Reach>> {
    let mut reachable = Vec::new();
    for project in access::projects_for(database, &agent.account).await? {
        let person = access::of(database, &agent.account, &project.id).await?;
        if let Some(reach) = reach(database, agent, project, person).await? {
            reachable.push(reach);
        }
    }
    Ok(reachable)
}
