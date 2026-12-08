use hypertext::prelude::*;

use crate::features::buckets::texts::t;
use crate::shell::layouts::layout;

pub struct RestoreStorePage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub default_name: &'a str,
    /// The copy's address under this node's domain, with `<name>` for its
    /// own.
    pub derived: Option<&'a str>,
    /// Where this node sends its backups, when that is not this machine.
    pub elsewhere: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a RestoreStorePage<'a>) -> impl Renderable + 'a {
    rsx! {
        <div class="stack-sm">
            <h1>(t("Restore into a copy"))</h1>
            <p class="tile-detail">(t("A new store beside this one, with its buckets and none of \
                 its keys. No bucket of the copy is public."))</p>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="restore-at">(t("Up to which moment"))</label>
            <input id="restore-at" name="at" type="text" autocomplete="off" class="mono"
                   placeholder="2026-08-16 14:32" autofocus>
            <p class="field-hint">(t("UTC. The newest backup at or before it; empty is the newest \
                 there is."))</p>
            @if let Some(destination) = page.elsewhere {
                <p class="field-hint">(t("Looked for on this machine and at "))<span class="mono">(destination)</span></p>
            }

            <label for="restore-into">(t("Call the copy"))</label>
            <input id="restore-into" name="into" type="text" autocomplete="off" class="mono"
                   placeholder=(page.default_name)>

            <label for="restore-hostname">(t("Address"))</label>
            @if let Some(derived) = page.derived {
                <input id="restore-hostname" name="hostname" type="text" autocomplete="off"
                       class="mono" placeholder=(derived)>
            } @else {
                <input id="restore-hostname" name="hostname" type="text" autocomplete="off"
                       class="mono" required>
            }
            <p class="field-hint">(t("It has to point at this node."))</p>

            <div class="actions">
                <button type="submit">(t("Restore"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
