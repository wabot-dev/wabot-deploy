use hypertext::prelude::*;

use crate::features::projects::texts::t;
use crate::shell::layouts::layout;

pub struct NewEnvGroupPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewEnvGroupPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <h1>(t("Create group"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="name">(t("Name"))</label>
            <input id="name" name="name" type="text" autocomplete="off" class="mono"
                   required autofocus placeholder="smtp">

            <label for="env">(t("Variables"))</label>
            <textarea id="env" name="env" autocomplete="off" rows="8" class="mono whole-lines"
                      placeholder="SMTP_HOST=mail.example.com"></textarea>

            <div class="actions">
                <button type="submit">(t("Create group"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
