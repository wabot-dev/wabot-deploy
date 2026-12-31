//! The form that makes a service.

use crate::domain::policies::presets;
use crate::features::services::texts::t;
use crate::shell::components::allowlist_field;
use crate::shell::layouts::layout;
use hypertext::prelude::*;

pub struct NewService<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub query_error: Option<&'a str>,
    /// What this node is called, for the first choice.
    pub here: Option<&'a str>,
    /// The other nodes that agreed to run containers for this one.
    pub elsewhere: &'a [crate::infra::network::Node],
    pub left: Option<u64>,
}

pub fn render<'a>(page: &'a NewService<'a>) -> impl Renderable + 'a {
    let action = page.action;
    let back = page.back;
    rsx! {
        <div class="stack-sm">
            <h1>(t("Create service"))</h1>
        </div>
        @if let Some(message) = &page.query_error {
            (layout::error_note(message))
        }
        (wabot::ui::hypertext::island_bare("fields", rsx! {
        <form method="post" action=(action) class="card stack">
            <label for="name">(t("Name"))</label>
            <input id="name" name="name" type="text" autocomplete="off" required autofocus>

            <label for="source">(t("Image"))</label>
            <select id="source" name="source">
                <option value="registry" selected>(t("From a registry"))</option>
                <option value="push">(t("The one I push"))</option>
            </select>
            <div class="stack-sm" data-when="source=registry">
                <input id="image" name="image" type="text" autocomplete="off" class="mono"
                       aria-label=(t("Image")) placeholder="docker.io/library/nginx:alpine"
                       data-required-when="source=registry">
            </div>
            <p class="field-hint" data-when="source=push">(t("It waits for the first push to its \
                 own repository. Its page shows the commands."))</p>

            @if !page.elsewhere.is_empty() {
                <label for="on">(t("Runs on"))</label>
                <select id="on" name="on">
                    <option value="" selected>(page.here.unwrap_or(t("this node")))</option>
                    @for node in page.elsewhere {
                        <option value=(&node.id)>(&node.name)</option>
                    }
                </select>
            }

            <label for="memory-size">(t("Memory"))</label>
            <input id="memory-size" name="memory" type="text" list="memory-sizes"
                   autocomplete="off" required
                   value=(presets::size_field(presets::DEFAULT_MEMORY))>
            <datalist id="memory-sizes">
                @for rung in presets::LADDER {
                    <option value=(presets::size_field(rung))></option>
                }
            </datalist>
            @if let Some(left) = page.left {
                @if page.elsewhere.is_empty() {
                    (left_to_promise(left))
                } @else {
                    <div data-when="on=">(left_to_promise(left))</div>
                }
            }

            <label for="cpu-size">(t("CPU"))</label>
            <input id="cpu-size" name="cpu" type="text" list="cpu-sizes"
                   autocomplete="off" required
                   value=(presets::cores_field(presets::DEFAULT_MILLICORES))>
            <datalist id="cpu-sizes">
                @for rung in presets::CPU_LADDER {
                    <option value=(presets::cores_field(rung))></option>
                }
            </datalist>
            <p class="field-hint">(t("Cores."))</p>

            <label for="env">(t("Environment"))</label>
            <textarea id="env" name="env" autocomplete="off" rows="6" class="mono whole-lines"
                      placeholder="KEY=value"></textarea>
            // **Asked for here, and born with it.** Decided by Jorge: an
            // empty list admits nobody, so a service is open only to whom
            // somebody wrote down when making it.
            (allowlist_field::choice(t("Who may connect to its names and published ports")))

            <div class="actions">
                <button type="submit">(t("Create service"))</button>
                <a class="btn btn-ghost" href=(back)>(t("Cancel"))</a>
            </div>
        </form>
        }))
    }
}

fn left_to_promise(left: u64) -> impl Renderable {
    rsx! {
        <p class="field-hint">(t("Left on this node: "))(crate::infra::node::memory::human(left))</p>
    }
}
