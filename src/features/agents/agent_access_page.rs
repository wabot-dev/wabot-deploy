//! What an agent asked for on a project, in front of the person who
//! answers it. Reached from the header's dot, from Your account › Agents
//! and from the link the agent shows in its chat.

use hypertext::prelude::*;

use crate::domain::values::agents_level::AgentLevel;
use crate::features::agents::agent_connect_page::ICON_AGENT;
use crate::features::agents::texts::t;
use crate::infra::accounts::ceremonies::Begun;
use crate::infra::agents::grants::Shown;
use crate::shell::components::passkey::Passkey as Prompt;
use crate::shell::layouts::layout;

pub struct AccessPage<'a> {
    pub asked: Option<&'a Shown>,
    /// The most that may be given: what was asked, or less when the
    /// project or this person's own standing allows less.
    pub most: Option<AgentLevel>,
    /// Whether the person answering owns the project asked about: control
    /// in an owner's agent reaches what only an owner does.
    pub owns: bool,
    pub verify: Option<&'a Begun>,
    pub error: Option<&'a str>,
}

pub fn level(level: AgentLevel) -> &'static str {
    match level {
        AgentLevel::Queries => t("Queries"),
        AgentLevel::Control => t("Control"),
    }
}

/// What a level gives, said where it is given: control of a project and
/// control of the node are one word and two different things to agree to.
fn what(level: AgentLevel, on_the_node: bool, owns: bool) -> &'static str {
    match (level, on_the_node, owns) {
        (AgentLevel::Queries, ..) => t("Queries — reads, and changes nothing"),
        (AgentLevel::Control, false, false) => {
            t("Control — deploys and changes what the project holds")
        }
        (AgentLevel::Control, false, true) => {
            t("Control — changes what the project holds, and may delete it")
        }
        (AgentLevel::Control, true, _) => {
            t("Control — changes the machine, its network and its organisations")
        }
    }
}

fn lasting(hours: i64) -> &'static str {
    match hours {
        1 => t("1 hour"),
        8 => t("8 hours"),
        24 => t("24 hours"),
        _ => t("7 days"),
    }
}

pub fn render<'a>(page: &'a AccessPage<'a>) -> impl Renderable + 'a {
    let approve = page.asked.zip(page.most).map(|(asked, most)| {
        let prompt = Prompt {
            verify: page.verify,
            ..Default::default()
        };
        let levels: Vec<AgentLevel> = AgentLevel::ALL
            .into_iter()
            .filter(|level| *level <= most)
            .rev()
            .collect();
        let form = rsx! {
            <form method="post" action=(format!("/account/agents/requests/{}/approve", asked.grant.id)) class="stack">
                <label class="field">
                    <span>(t("Give it"))</span>
                    <select name="level">
                        @for offered in &levels {
                            <option value=(offered.as_str())>(what(*offered, asked.grant.project_id.is_none(), page.owns))</option>
                        }
                    </select>
                </label>
                <label class="field">
                    <span>(t("For"))</span>
                    <select name="hours">
                        @for hours in most.hours() {
                            <option value=(hours.to_string())>(lasting(*hours))</option>
                        }
                    </select>
                </label>
                (prompt.fields())
                <button type="submit">(t("Approve"))</button>
            </form>
        }
        .render()
        .into_inner();
        let rendered = prompt.around(form).render().into_inner();
        rendered
    });
    rsx! {
    <h1>(t("An agent asks for access"))</h1>
    <div class="reading stack">
        @if let Some(message) = &page.error {
            (layout::error_note(message))
        }
        @if let Some(asked) = page.asked {
            <div class="items">
                <div class="item">
                    <span class="glyph">(hypertext::Raw::dangerously_create(ICON_AGENT))</span>
                    <div>
                        <p class="item-name">(&asked.client_name)" · "(asked.project_name.as_deref().unwrap_or_else(|| t("This node")))</p>
                        <p class="item-meta">
                            (t("asks for "))(level(asked.grant.asked))" · "(layout::when(asked.grant.created_at))
                        </p>
                        @if !asked.grant.reason.is_empty() {
                            <p class="item-meta">(t("It says: "))(&asked.grant.reason)</p>
                        }
                    </div>
                </div>
            </div>
            <p class="card-label">(t("Code"))" "<span class="mono">(&asked.grant.code)</span></p>
            <p class="field-hint">(t("The agent shows this code in its chat. A request with a code you never saw there is not yours: refuse it."))</p>
            @if let Some(form) = &approve {
                (hypertext::Raw::dangerously_create(form))
            } @else {
                @if asked.grant.project_id.is_some() {
                    <p class="field-hint">(t("This project is closed to agents, so there is nothing to give."))</p>
                } @else {
                    <p class="field-hint">(t("This node is closed to agents, so there is nothing to give."))</p>
                }
            }
            <form method="post" action=(format!("/account/agents/requests/{}/refuse", asked.grant.id))>
                <button type="submit" class="btn btn-secondary">(t("Refuse"))</button>
            </form>
        } @else {
            <p class="field-hint">(t("No agent is asking. A request waits five minutes."))</p>
        }
    </div>
    }
}
