//! Node › Capabilities › Agents: the most an agent can hold on the node
//! itself, and what each one holds now.

use hypertext::prelude::*;

use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::texts::t;
use crate::infra::accounts::ceremonies::Begun;
use crate::infra::agents::grants::Shown;
use crate::shell::components::passkey::Passkey as Prompt;
use crate::shell::texts::sentences;

pub struct NodeAgents {
    pub ceiling: Option<AgentLevel>,
    pub held: Vec<Shown>,
    pub verify: Option<Begun>,
    pub now: i64,
    /// Where its forms come back to.
    pub here: String,
}

fn level(level: AgentLevel) -> &'static str {
    match level {
        AgentLevel::Queries => t("Queries"),
        AgentLevel::Control => t("Control"),
    }
}

/// The closed answer first: it is what a node is until somebody says
/// otherwise.
fn choices() -> [(&'static str, Option<AgentLevel>, &'static str, &'static str); 3] {
    [
        (
            "nobody",
            None,
            t("Nobody"),
            t("No agent can ask for the node itself, whoever approves."),
        ),
        (
            "queries",
            Some(AgentLevel::Queries),
            t("Queries"),
            t("An administrator's agent may read it: nodes, settings, organisations, people."),
        ),
        (
            "control",
            Some(AgentLevel::Control),
            t("Control"),
            t("An administrator's agent may also change them, and that reaches everything that runs here. A project closed to agents is still not entered, and what makes a way in is done here."),
        ),
    ]
}

pub fn card(agents: &NodeAgents) -> impl Renderable + '_ {
    let prompt = Prompt {
        verify: agents.verify.as_ref(),
        ..Default::default()
    };
    let form = rsx! {
        <form method="post" action="/node/agents/node" class="stack">
            <input type="hidden" name="from" value=(format!("{}#agents-node", agents.here))>
            @for (word, ceiling, label, hint) in choices() {
                <label class="check">
                    @if ceiling == agents.ceiling {
                        <input type="radio" name="agents" value=(word) checked>
                    } @else {
                        <input type="radio" name="agents" value=(word)>
                    }
                    <span><strong>(label)</strong>" — "(hint)</span>
                </label>
            }
            (prompt.fields())
            <div class="actions">
                <button class="btn btn-secondary" type="submit">(t("Save"))</button>
            </div>
        </form>
    }
    .render()
    .into_inner();
    let form = prompt.around(form).render().into_inner();
    rsx! {
        <section class="stack" id="agents-node">
            <p class="card-label">(t("What an agent may hold on this node"))</p>
            <div class="card stack">
                (hypertext::Raw::dangerously_create(&form))
                <p class="field-hint">(t("The most anybody can grant. Each agent still asks, and what it is given ends on its own."))</p>
            </div>
            @if !agents.held.is_empty() {
                <p class="card-label">(t("Held now"))</p>
                <div class="items">
                    @for held in &agents.held {
                        <div class="item">
                            <div>
                                <p class="item-name">(sentences::agent_of(&held.client_name, &held.username))</p>
                                <p class="item-meta">
                                    (held.grant.level.map(level).unwrap_or_default())
                                    " · "(sentences::ends_in((held.grant.expires_at - agents.now) / 1000))
                                    @if !held.grant.reason.is_empty() {
                                        " · "(&held.grant.reason)
                                    }
                                </p>
                            </div>
                            <div class="item-actions">
                                <form method="post" action=(format!("/account/agents/grants/{}/withdraw", held.grant.id))>
                                    <input type="hidden" name="from" value=(format!("{}#agents-node", agents.here))>
                                    <button type="submit" class="btn btn-ghost btn-sm">(t("Take back"))</button>
                                </form>
                            </div>
                        </div>
                    }
                </div>
            }
        </section>
    }
}
