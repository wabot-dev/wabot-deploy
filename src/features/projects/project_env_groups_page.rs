use hypertext::prelude::*;

use crate::domain::entities::env_group::EnvGroup;
use crate::domain::entities::project::Project;
use crate::domain::values::roles::Access;
use crate::features::projects::project_settings_tabs_component::{
    project_settings_tabs, ProjectSettingsTab,
};
use crate::features::projects::project_tabs_component::{project_tabs, ProjectPlace};
use crate::features::projects::texts::t;
use crate::shell::components::confirm::{confirm, Confirm};
use crate::shell::layouts::layout;

pub struct ProjectEnvGroups<'a> {
    pub project: &'a Project,
    pub allowed: Access,
    pub groups: &'a [(EnvGroup, Vec<String>)],
    pub query_error: Option<&'a str>,
}

pub fn render<'a>(page: &'a ProjectEnvGroups<'a>) -> impl Renderable + 'a {
    let project = page.project;
    let base = format!("/projects/{}/env-groups", project.slug);
    let at = ProjectSettingsTab::Environment.path(&project.slug);
    rsx! {
        <div class="split">
            <div class="stack-sm">
                <h1>(&project.name)</h1>
            </div>
            <span class="who">(t("You are: "))(page.allowed.label())</span>
        </div>
        (project_tabs(project, page.allowed, ProjectPlace::Settings))
        (project_settings_tabs(&project.slug, ProjectSettingsTab::Environment))
        @if let Some(message) = &page.query_error {
            (layout::error_note(message))
        }

        <div class="actions">
            <a class="btn btn-secondary" href=(format!("{at}/new"))>(t("Create group"))</a>
        </div>
        <p class="tile-detail">(t("Variables several services read — an SMTP account, an error \
             tracker's key — kept once. A service joins a group on its own Environment tab, and a \
             variable of its own wins over the same one in a group."))</p>

        @for (group, users) in page.groups {
            <section class="card stack" id=(format!("group-{}", group.name))>
                <div class="split">
                    <p class="card-label mono">(&group.name)</p>
                    @if users.is_empty() {
                        <span class="who">(t("No service has joined it"))</span>
                    } @else {
                        <span class="who">(t("Joined by "))(users.join(", "))</span>
                    }
                </div>
                <form method="post" action=(format!("{base}/{}", group.name)) class="stack">
                    <textarea name="env" autocomplete="off" rows="5" class="mono"
                              aria-label=(t("Variables"))
                              placeholder="KEY=value">(
                        group.env.iter()
                            .map(|(key, value)| format!("{key}={value}\n"))
                            .collect::<String>()
                    )</textarea>
                    <p class="field-hint">(t("Saving redeploys every running service that joined it, \
                         with the release it is on."))</p>
                    <div class="actions">
                        <button type="submit">(t("Save"))</button>
                    </div>
                </form>
                @if users.is_empty() {
                    <div>
                        (confirm(Confirm {
                            action: &format!("{base}/{}/delete", group.name),
                            label: t("Delete group"),
                            subject: &group.name,
                            consequence: t("Its variables go with it. It cannot be undone."),
                            ..Confirm::default()
                        }))
                    </div>
                }
            </section>
        }
    }
}
