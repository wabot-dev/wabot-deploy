use hypertext::prelude::*;

use crate::domain::values::roles::ProjectRole;
use crate::features::projects::people_card_component::role_in_full;
use crate::features::projects::texts::t;
use crate::shell::layouts::layout;

pub struct NewMemberPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewMemberPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <h1>(t("Add person"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="member">(t("Username"))</label>
            // Named `member` and never `username`: Safari takes a field
            // called that for a login, whatever `autocomplete` says, and
            // offers the operator their own account.
            <input id="member" name="member" type="text" autocomplete="off" required autofocus>
            <p class="field-hint">(t("They need an account here already."))</p>

            <label for="role">(t("Can"))</label>
            <select id="role" name="role">
                @for role in ProjectRole::ALL {
                    <option value=(role.as_str())>(role_in_full(role))</option>
                }
            </select>

            <div class="actions">
                <button type="submit">(t("Add person"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
