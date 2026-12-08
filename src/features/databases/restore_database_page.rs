use hypertext::prelude::*;

use crate::domain::entities::database::Engine;
use crate::features::databases::texts::t;
use crate::infra::backup::Window;
use crate::shell::layouts::layout;

pub struct RestoreDatabasePage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub engine: Engine,
    pub window: &'a Window,
    pub default_name: &'a str,
    /// Where this node sends its backups, when that is not this machine.
    pub elsewhere: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a RestoreDatabasePage<'a>) -> impl Renderable + 'a {
    // Later than the end of the window is a moment the archive cannot
    // answer for, so the end is what the field suggests.
    let latest = match page.window {
        Window::Between { to, .. } => layout::typed(*to),
        Window::OnlyTheBackup { at } => layout::typed(*at),
        _ => "2026-08-16 14:32".to_string(),
    };
    rsx! {
        <div class="stack-sm">
            <h1>(t("Restore into a copy"))</h1>
            <p class="tile-detail">(t("A new database beside this one, with the same credentials. \
                 This one keeps running."))</p>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="restore-at">(t("Up to which moment"))</label>
            <input id="restore-at" name="at" type="text" autocomplete="off" class="mono"
                   placeholder=(&latest) autofocus>
            @if page.engine == Engine::Postgres {
                @if let Window::Between { from, to, .. } = page.window {
                    <p class="field-hint">
                        (t("Any moment between "))<span class="mono">(layout::exactly(*from))</span>
                        (t(" and "))<span class="mono">(layout::exactly(*to))</span>
                    </p>
                }
                <p class="field-hint">(t("UTC. Empty is the latest moment there is."))</p>
            } @else {
                <p class="field-hint">(t("UTC. The newest backup at or before it; empty is the \
                     newest there is."))</p>
            }
            @if let Some(destination) = page.elsewhere {
                <p class="field-hint">(t("Looked for on this machine and at "))<span class="mono">(destination)</span></p>
            }

            <label for="restore-into">(t("Call the copy"))</label>
            <input id="restore-into" name="into" type="text" autocomplete="off" class="mono"
                   placeholder=(page.default_name)>

            <div class="actions">
                <button type="submit">(t("Restore"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
