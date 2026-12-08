use hypertext::prelude::*;

use crate::domain::entities::project::Project;
use crate::features::people::node_user_invite_person_page::into_a_project;
use crate::features::people::texts::t;
use crate::infra::accounts::ceremonies::Begun;
use crate::shell::components::passkey::Passkey;
use crate::shell::layouts::layout;

pub struct InvitePage<'a> {
    pub projects: &'a [Project],
    pub verify: Option<&'a Begun>,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a InvitePage<'a>) -> impl Renderable + 'a {
    let prompt = Passkey {
        verify: page.verify,
        ..Default::default()
    };
    let form = rsx! {
        <form method="post" action="/people/invite" class="card stack">
            (prompt.fields())
            <label for="node_role">(t("In this organisation"))</label>
            <select id="node_role" name="node_role">
                <option value="member">(t("Member — the projects they are added to"))</option>
                <option value="admin">(t("Administrator — every project of this organisation"))</option>
            </select>
            (into_a_project(page.projects))
            <p class="field-hint">(t("The next page shows a link that works once, for seven days."))</p>
            <div class="actions">
                <button type="submit">(t("Create invitation"))</button>
                <a class="btn btn-ghost" href="/people">(t("Cancel"))</a>
            </div>
        </form>
    }
    .render()
    .into_inner();
    let form =
        wabot::ui::hypertext::island_bare("fields", hypertext::Raw::dangerously_create(form))
            .render()
            .into_inner();
    let form = prompt.around(form).render().into_inner();
    rsx! {
        <h1>(t("Invite somebody"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        (hypertext::Raw::dangerously_create(&form))
    }
}
