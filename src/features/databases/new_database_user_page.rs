use hypertext::prelude::*;

use crate::domain::entities::database_user::Access;
use crate::features::databases::texts::t;
use crate::shell::layouts::layout;

pub struct NewDatabaseUserPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewDatabaseUserPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <h1>(t("Create user"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="user-name">(t("Name"))</label>
            <input id="user-name" name="name" type="text" autocomplete="off" required autofocus
                   class="mono" placeholder="reports" pattern="[a-z][a-z0-9_]{1,31}">

            <label for="user-access">(t("It may"))</label>
            <select id="user-access" name="access">
                @for access in Access::OFFERED {
                    @if access == Access::Read {
                        <option value=(access.as_str()) selected>(t(access.label()))</option>
                    } @else {
                        <option value=(access.as_str())>(t(access.label()))</option>
                    }
                }
            </select>

            <div class="actions">
                <button type="submit">(t("Create user"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
