use hypertext::prelude::*;

use crate::features::projects::texts::t;
use crate::shell::layouts::layout;

pub struct NewAllowlistSetPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewAllowlistSetPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <h1>(t("Create list"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="name">(t("Name"))</label>
            <input id="name" name="name" type="text" autocomplete="off" class="mono"
                   required autofocus placeholder="office">

            <label for="allowlist">(t("Addresses and ranges"))</label>
            <textarea id="allowlist" name="allowlist" autocomplete="off" rows="6" class="mono"
                      placeholder="203.0.113.5 office"></textarea>
            <p class="field-hint">(t("One address or range per line, and a note after it if you like."))</p>

            <div class="actions">
                <button type="submit">(t("Create list"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
