//! Your account › Agents: the programs that may call this console as
//! you, what each one holds and until when, and what one is asking for.

use hypertext::prelude::*;

use crate::domain::entities::agent::Connection;
use crate::domain::values::agents_level::AgentLevel;
use crate::features::account::account_tabs_component::tabs;
use crate::features::account::texts::t;
use crate::infra::agents::grants::Shown;
use crate::shell::layouts::layout;
use crate::shell::texts::sentences;

/// XSS SAFETY: a constant, never a value from a request.
const ICON_AGENT: &str = r#"<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="8" width="16" height="11" rx="2.5"/><path d="M12 8V4.5M9 13v1.5M15 13v1.5M2 13v2M22 13v2"/></svg>"#;

pub struct AgentsPage<'a> {
    pub username: &'a str,
    pub connections: &'a [Connection],
    /// What they hold now, on any project.
    pub held: &'a [Shown],
    /// What one of them is asking for and nobody has answered.
    pub waiting: &'a [Shown],
    /// Where an agent is pointed to connect, when this node answers them.
    pub endpoint: Option<&'a str>,
    pub now: i64,
    pub error: Option<&'a str>,
}

fn level(level: AgentLevel) -> &'static str {
    match level {
        AgentLevel::Queries => t("Queries"),
        AgentLevel::Control => t("Control"),
    }
}

pub fn render<'a>(page: &'a AgentsPage<'a>) -> impl Renderable + 'a {
    let count = sentences::agents_connected(page.connections.len());
    rsx! {
    (tabs("agents", page.username))
    <div class="reading stack">
        @if let Some(message) = &page.error {
            (layout::error_note(message))
        }
        @if !page.waiting.is_empty() {
            <p class="card-label">(t("Asking"))</p>
            <div class="items">
                @for asked in page.waiting {
                    <div class="item">
                        <span class="glyph">(hypertext::Raw::dangerously_create(ICON_AGENT))</span>
                        <div>
                            <p class="item-name">(&asked.client_name)" · "(asked.project_name.as_deref().unwrap_or_else(|| t("This node")))</p>
                            <p class="item-meta">
                                (level(asked.grant.asked))" · "(layout::when(asked.grant.created_at))
                                " · "<span class="mono">(&asked.grant.code)</span>
                            </p>
                        </div>
                        <div class="item-actions">
                            <a class="btn btn-sm" href=(format!("/account/agents/requests/{}", asked.grant.id))>(t("Answer"))</a>
                        </div>
                    </div>
                }
            </div>
        }
        <div class="list-head">
            <p class="card-label">(count)</p>
        </div>
        @if page.connections.is_empty() {
            @if let Some(endpoint) = page.endpoint {
                <p class="field-hint">(t("To connect one, give it this address:"))" "<span class="mono">(endpoint)</span></p>
            } @else {
                <p class="field-hint">(t("This node does not answer agents."))</p>
            }
        } @else {
            <div class="items">
                @for connection in page.connections {
                    <div class="item">
                        <span class="glyph">(hypertext::Raw::dangerously_create(ICON_AGENT))</span>
                        <div>
                            <p class="item-name">(&connection.client_name)</p>
                            <p class="item-meta">
                                (sentences::connected_since(&layout::when(connection.created_at)))
                                " · "(sentences::last_used(&layout::when(connection.last_used_at)))
                                @if let Some(address) = &connection.last_address {
                                    " · "<span class="mono">(address)</span>
                                }
                            </p>
                            @for held in page.held.iter().filter(|held| held.grant.connection_id == connection.id) {
                                <form method="post" class="item-meta"
                                      action=(format!("/account/agents/grants/{}/withdraw", held.grant.id))>
                                    @match (&held.project_slug, &held.project_name) {
                                        (Some(slug), Some(name)) => {
                                            <a href=(format!("/projects/{slug}"))>(name)</a>
                                        }
                                        _ => { <a href="/node/allows#agents">(t("This node"))</a> }
                                    }
                                    " · "(held.grant.level.map(level).unwrap_or_default())
                                    " · "(sentences::ends_in((held.grant.expires_at - page.now) / 1000))" "
                                    <button type="submit" class="btn btn-ghost btn-sm">(t("Take back"))</button>
                                </form>
                            }
                        </div>
                        <div class="item-actions">
                            <form method="post" action=(format!("/account/agents/{}/withdraw", connection.id))>
                                <button type="submit" class="btn btn-ghost btn-sm">(t("Disconnect"))</button>
                            </form>
                        </div>
                    </div>
                }
            </div>
        }
    </div>
    }
}
