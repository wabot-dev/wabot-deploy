//! Project › Settings › Agents: the most any agent can ever hold here,
//! and what each one holds now.

use hypertext::prelude::*;

use crate::domain::entities::project::Project;
use crate::domain::values::agents_level::AgentLevel;
use crate::domain::values::roles::Access;
use crate::features::projects::project_settings_tabs_component::{
    project_settings_tabs, ProjectSettingsTab,
};
use crate::features::projects::project_tabs_component::{project_tabs, ProjectPlace};
use crate::features::projects::texts::t;
use crate::infra::accounts::ceremonies::Begun;
use crate::infra::agents::grants::Shown;
use crate::shell::components::passkey::Passkey as Prompt;
use crate::shell::layouts::layout;
use crate::shell::texts::sentences;

pub struct ProjectAgents<'a> {
    pub project: &'a Project,
    pub allowed: Access,
    pub ceiling: Option<AgentLevel>,
    pub held: &'a [Shown],
    pub verify: Option<&'a Begun>,
    pub now: i64,
    pub query_error: Option<&'a str>,
}

fn level(level: AgentLevel) -> &'static str {
    match level {
        AgentLevel::Queries => t("Queries"),
        AgentLevel::Control => t("Control"),
    }
}

/// The three answers, the closed one first: it is what a project is
/// until somebody says otherwise.
fn choices() -> [(&'static str, Option<AgentLevel>, &'static str, &'static str); 3] {
    [
        (
            "nobody",
            None,
            t("Nobody"),
            t("No agent can ask for this project, whoever approves."),
        ),
        (
            "queries",
            Some(AgentLevel::Queries),
            t("Queries"),
            t("An agent may read it: services, settings, logs. Never the value of a variable."),
        ),
        (
            "control",
            Some(AgentLevel::Control),
            t("Control"),
            t("An agent may also change what it holds, and an owner's may delete it. Whoever controls what runs can read its secrets."),
        ),
    ]
}

pub fn render<'a>(page: &'a ProjectAgents<'a>) -> impl Renderable + 'a {
    let project = page.project;
    let editable = page.allowed.may_administer() && project.is_ours();
    let form = editable.then(|| {
        let prompt = Prompt {
            verify: page.verify,
            ..Default::default()
        };
        let form = rsx! {
            <form method="post" action=(format!("/projects/{}/settings/agents", project.slug)) class="stack">
                @for (word, ceiling, label, hint) in choices() {
                    <label class="check">
                        @if ceiling == page.ceiling {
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
        let rendered = prompt.around(form).render().into_inner();
        rendered
    });
    rsx! {
        <div class="split">
            <div class="stack-sm">
                <h1>(&project.name)</h1>
            </div>
            <span class="who">(t("You are: "))(t(page.allowed.label()))</span>
        </div>
        (project_tabs(project, page.allowed, ProjectPlace::Settings))
        (project_settings_tabs(&project.slug, ProjectSettingsTab::Agents))
        @if let Some(message) = &page.query_error {
            (layout::error_note(message))
        }

        <section class="card stack" id="ceiling">
            <p class="card-label">(t("What an agent may hold here"))</p>
            @if let Some(form) = &form {
                (hypertext::Raw::dangerously_create(form))
                <p class="field-hint">(t("The most anybody can grant. Each agent still asks, and what it is given ends on its own."))</p>
            } @else {
                <p class="field-hint">
                    @match page.ceiling {
                        None => { (t("Nobody")) }
                        Some(ceiling) => { (level(ceiling)) }
                    }
                </p>
                <p class="field-hint">(t("An owner of this project decides it."))</p>
            }
        </section>

        <section class="card stack" id="held">
            <p class="card-label">(t("Held now"))</p>
            @if page.held.is_empty() {
                <p class="field-hint">(t("No agent holds anything here."))</p>
            } @else {
                <div class="items">
                    @for held in page.held {
                        <div class="item">
                            <div>
                                <p class="item-name">(sentences::agent_of(&held.client_name, &held.username))</p>
                                <p class="item-meta">
                                    (held.grant.level.map(level).unwrap_or_default())
                                    " · "(sentences::ends_in((held.grant.expires_at - page.now) / 1000))
                                    @if !held.grant.reason.is_empty() {
                                        " · "(&held.grant.reason)
                                    }
                                </p>
                            </div>
                            @if editable {
                                <div class="item-actions">
                                    <form method="post" action=(format!("/account/agents/grants/{}/withdraw", held.grant.id))>
                                        <input type="hidden" name="from" value=(ProjectSettingsTab::Agents.path(&project.slug))>
                                        <button type="submit" class="btn btn-ghost btn-sm">(t("Take back"))</button>
                                    </form>
                                </div>
                            }
                        </div>
                    }
                </div>
            }
        </section>
    }
}
