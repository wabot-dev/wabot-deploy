//! An agent asking to connect, in front of the person it would act for.

use hypertext::prelude::*;

use crate::features::agents::texts::t;
use crate::infra::accounts::ceremonies::Begun;
use crate::shell::components::passkey::Passkey as Prompt;
use crate::shell::layouts::layout;

/// XSS SAFETY: a constant, never a value from a request.
pub const ICON_AGENT: &str = r#"<svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><rect x="4" y="8" width="16" height="11" rx="2.5"/><path d="M12 8V4.5M9 13v1.5M15 13v1.5M2 13v2M22 13v2"/></svg>"#;

pub struct Asking<'a> {
    pub request_id: &'a str,
    /// What the client calls itself. Its own word.
    pub name: Option<&'a str>,
    /// Where it sends the person back to, which is not its own word.
    pub redirect_host: &'a str,
    /// The console it would call, as the person knows it.
    pub console: &'a str,
}

pub struct ConnectPage<'a> {
    pub asking: Option<Asking<'a>>,
    pub verify: Option<&'a Begun>,
    pub error: Option<&'a str>,
}

/// Both forms are the browser's to send (`data-wabot-reload`): each is
/// answered with a redirect to the client's own address, and a script
/// that follows a redirect to another origin is refused what comes back.
pub fn render<'a>(page: &'a ConnectPage<'a>) -> impl Renderable + 'a {
    let connect = page.asking.as_ref().map(|asking| {
        let prompt = Prompt {
            verify: page.verify,
            ..Default::default()
        };
        let form = rsx! {
            <form method="post" action=(format!("/account/agents/connect/{}/approve", asking.request_id)) data-wabot-reload>
                (prompt.fields())
                <button type="submit">(t("Connect"))</button>
            </form>
        }
        .render()
        .into_inner();
        let rendered = prompt.around(form).render().into_inner();
        rendered
    });
    rsx! {
    <h1>(t("An agent asks to connect"))</h1>
    <div class="reading stack">
        @if let Some(message) = &page.error {
            (layout::error_note(message))
        }
        @if let Some(asking) = &page.asking {
            <div class="items">
                <div class="item">
                    <span class="glyph">(hypertext::Raw::dangerously_create(ICON_AGENT))</span>
                    <div>
                        <p class="item-name">(asking.name.unwrap_or(asking.redirect_host))</p>
                        <p class="item-meta">
                            (t("sends you back to "))<span class="mono">(asking.redirect_host)</span>
                        </p>
                        <p class="item-meta">
                            (t("to call "))<span class="mono">(asking.console)</span>(t(" as you"))
                        </p>
                    </div>
                </div>
            </div>
            <p class="field-hint">(t("Its name is its own word. Where it sends you back is not: check it."))</p>
            <p class="field-hint">(t("Connecting gives it nothing on any project. It asks for each, and you answer here."))</p>
            <div class="actions">
                @if let Some(form) = &connect {
                    (hypertext::Raw::dangerously_create(form))
                }
                <form method="post" action=(format!("/account/agents/connect/{}/refuse", asking.request_id)) data-wabot-reload>
                    <button type="submit" class="btn btn-secondary">(t("Refuse"))</button>
                </form>
            </div>
        } @else {
            <p class="field-hint">(t("No agent is asking to connect. Start again from the agent."))</p>
        }
    </div>
    }
}
