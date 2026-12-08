use hypertext::prelude::*;

use crate::features::services::texts::{t, word};
use crate::shell::layouts::layout;

pub struct NewVolumePage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewVolumePage<'a>) -> impl Renderable + 'a {
    rsx! {
        <div class="stack-sm">
            <h1>(t("Add volume"))</h1>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(word(message)))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="volume-path">(t("Path in the container"))</label>
            <input id="volume-path" name="path" type="text" autocomplete="off"
                   class="mono" required autofocus placeholder="/var/lib/ghost/content">
            <p class="field-hint">(t("One directory per copy, on the node that runs it. What the \
                 image has at that path is hidden by it."))</p>

            <label for="volume-name">(t("Name"))</label>
            <input id="volume-name" name="name" type="text" autocomplete="off"
                   class="mono" placeholder=(t("the last part of the path"))>

            <div class="actions">
                <button type="submit">(t("Add volume"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
