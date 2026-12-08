use hypertext::prelude::*;

use crate::domain::entities::project::Project;
use crate::domain::values::roles::ProjectRole;
use crate::features::people::texts::t;
use crate::features::projects::people_card_component::role_in_full;
use crate::infra::accounts::ceremonies::Begun;
use crate::shell::components::passkey::Passkey;
use crate::shell::layouts::layout;

pub struct InvitePage<'a> {
    pub projects: &'a [Project],
    pub verify: Option<&'a Begun>,
    pub error: Option<&'a str>,
}

/// The project a member starts in. An administrator is asked for none:
/// they reach every one.
pub fn into_a_project<'a>(projects: &'a [Project]) -> impl Renderable + 'a {
    rsx! {
        @if !projects.is_empty() {
            <div class="stack" data-when="node_role=member">
                <label for="project">(t("Into a project"))</label>
                <select id="project" name="project">
                    <option value="">(t("Nothing yet"))</option>
                    @for project in projects {
                        <option value=(&project.slug)>(&project.name)</option>
                    }
                </select>
                <div class="stack" data-when="project">
                    <label for="project_role">(t("As"))</label>
                    <select id="project_role" name="project_role">
                        @for role in ProjectRole::ALL {
                            <option value=(role.as_str())>(role_in_full(role))</option>
                        }
                    </select>
                </div>
            </div>
        }
    }
}

pub fn render<'a>(page: &'a InvitePage<'a>) -> impl Renderable + 'a {
    let prompt = Passkey {
        verify: page.verify,
        ..Default::default()
    };
    let form = rsx! {
        <form method="post" action="/people/invite" class="card stack">
            (prompt.fields())
            <label for="node_role">(t("On this node"))</label>
            <select id="node_role" name="node_role">
                <option value="member">(t("Member — their own projects"))</option>
                <option value="admin">(t("Administrator — everything"))</option>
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
