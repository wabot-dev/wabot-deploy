use hypertext::prelude::*;

use crate::features::buckets::texts::t;
use crate::infra::accounts::ceremonies::Begun;
use crate::shell::components::passkey::Passkey;
use crate::shell::layouts::layout;

pub struct NewBucketKeyPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub verify: Option<&'a Begun>,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewBucketKeyPage<'a>) -> impl Renderable + 'a {
    let prompt = Passkey {
        verify: page.verify,
        ..Default::default()
    };
    let form = rsx! {
        <form method="post" action=(page.action) class="card stack">
            (prompt.fields())
            <label for="key-name">(t("What it is for"))</label>
            <input id="key-name" name="name" type="text" autocomplete="off" required autofocus
                   placeholder="web">

            <label for="key-access">(t("It may"))</label>
            <select id="key-access" name="access">
                <option value="read_write" selected>(t("Reads and writes"))</option>
                <option value="read_only">(t("Reads only"))</option>
            </select>

            <div class="actions">
                <button type="submit">(t("Create key"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
    .render()
    .into_inner();
    let form = prompt.around(form).render().into_inner();
    rsx! {
        <h1>(t("Create key"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        (hypertext::Raw::dangerously_create(&form))
    }
}
