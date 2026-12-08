use hypertext::prelude::*;

use crate::features::organisations::texts::t;
use crate::shell::layouts::layout;

pub struct NewOrganisationPage<'a> {
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewOrganisationPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <div class="stack-sm">
            <h1>(t("Create organisation"))</h1>
            <p class="tile-detail">(t("Its projects, people and console are its own."))</p>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action="/organisations" class="card stack">
            <label for="name">(t("Name"))</label>
            <input id="name" name="name" type="text" autocomplete="off" required autofocus>
            <div class="actions">
                <button type="submit">(t("Create organisation"))</button>
                <a class="btn btn-ghost" href="/organisations">(t("Cancel"))</a>
            </div>
        </form>
    }
}
