//! The form that makes a managed database.

use crate::domain::entities::database::{Engine, Mode};
use crate::domain::policies::{mysql, postgres, presets, valkey};
use crate::features::databases::texts::t;
use crate::shell::layouts::layout;
use hypertext::prelude::*;

use crate::features::databases::create_database_command::DEFAULT_PRESET;

pub struct NewDatabase<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub query_error: Option<&'a str>,
    /// What this node is called, for the first choice.
    pub here: Option<&'a str>,
    /// The other nodes that agreed to keep data for this one.
    pub elsewhere: &'a [crate::infra::network::Node],
}

pub fn render<'a>(page: &'a NewDatabase<'a>) -> impl Renderable + 'a {
    let action = page.action;
    let back = page.back;
    rsx! {
        <div class="stack-sm">
            <h1>(t("Create database"))</h1>
        </div>
        @if let Some(message) = &page.query_error {
            (layout::error_note(message))
        }
        (wabot::ui::hypertext::island_bare("fields", rsx! {
        <form method="post" action=(action) class="card stack">
            <label for="name">(t("Name"))</label>
            <input id="name" name="name" type="text" autocomplete="off" required autofocus>

            <label for="engine">(t("Engine"))</label>
            <select id="engine" name="engine">
                @for engine in Engine::OFFERED {
                    @if engine == Engine::Postgres {
                        <option value=(engine.as_str()) selected>(engine.label())</option>
                    } @else {
                        <option value=(engine.as_str())>(engine.label())</option>
                    }
                }
            </select>

            @for engine in Engine::OFFERED {
                <div class="stack-sm" data-when=(format!("engine={}", engine.as_str()))>
                    <label for=(format!("{}-version", engine.as_str()))>(t("Version"))</label>
                    <select id=(format!("{}-version", engine.as_str()))
                            name=(format!("{}_version", engine.as_str()))>
                        @for version in engine.versions() {
                            @if *version == engine.default_version() {
                                <option value=(version) selected>(engine.label())" "(version)</option>
                            } @else {
                                <option value=(version)>(engine.label())" "(version)</option>
                            }
                        }
                    </select>
                </div>
            }
            <div class="stack-sm" data-when="engine=valkey">
                <label for="valkey-mode">(t("Keeps"))</label>
                <select id="valkey-mode" name="valkey_mode">
                    <option value="store" selected>(t("A store: kept on disk and backed up"))</option>
                    <option value="cache">(t("A cache: a restart empties it"))</option>
                </select>
            </div>
            <p class="field-hint">(t("Cannot be changed later."))</p>

            <label class="check">
                <input type="checkbox" name="custom_image" value="1">
                (t("Use my own image"))
            </label>
            <div class="stack-sm" data-when="custom_image">
                <p class="form-warning">(t("Not guaranteed to work. It has to be built on the \
                     engine's official image, at the version above."))</p>
                <label for="image">(t("Image reference"))</label>
                <input id="image" name="image" type="text" autocomplete="off" class="mono"
                       placeholder="docker.io/…" data-required-when="custom_image">
                <p class="field-hint" data-when="engine=postgres">(t("For vector search: "))
                    <code>"docker.io/pgvector/pgvector:pg17-trixie"</code></p>
            </div>

            @for engine in Engine::OFFERED {
                <div class="stack-sm" data-when=(format!("engine={}", engine.as_str()))>
                    <label for=(format!("{}-memory", engine.as_str()))>(t("Memory"))</label>
                    <select id=(format!("{}-memory", engine.as_str()))
                            name=(format!("{}_memory", engine.as_str()))>
                        @for rung in presets::LADDER.into_iter().filter(|rung| *rung >= engine.floor()) {
                            @if rung == DEFAULT_PRESET {
                                <option value=(rung.to_string()) selected>(presets::label(rung))</option>
                            } @else {
                                <option value=(rung.to_string())>(presets::label(rung))</option>
                            }
                        }
                    </select>
                    @for rung in presets::LADDER.into_iter().filter(|rung| *rung >= engine.floor()) {
                        <div data-when=(format!("{}_memory={rung}", engine.as_str()))>
                            (what_it_gives(engine, rung))
                        </div>
                    }
                </div>
            }

            @if !page.elsewhere.is_empty() {
                <label for="on">(t("Runs on"))</label>
                <select id="on" name="on">
                    <option value="" selected>(page.here.unwrap_or(t("this node")))</option>
                    @for node in page.elsewhere {
                        <option value=(&node.id)>(&node.name)</option>
                    }
                </select>
                <p class="field-hint">(t("Cannot be moved later."))</p>
            }

            // Asked for here, as a service's is: a database published
            // later is open only to whom was written down now.
            (crate::shell::components::allowlist_field::choice(
                t("Who may connect once it is published")))

            <div class="actions">
                <button type="submit">(t("Create database"))</button>
                <a class="btn btn-ghost" href=(back)>(t("Cancel"))</a>
            </div>
        </form>
        }))
    }
}

/// What a size gives the engine: the number in the selector is the
/// container's ceiling, and these are the ones that decide whether a query
/// runs.
fn what_it_gives(engine: Engine, rung: u64) -> impl Renderable {
    let megabytes = |bytes: u64| format!("{} MB", bytes / (1024 * 1024));
    rsx! {
        @match engine {
            Engine::Mysql => {
                <p class="field-hint">
                    <code>"innodb_buffer_pool_size"</code>" "
                    (format!("{} MB", mysql::tuning(rung).buffer_pool_mb))
                    " · "(mysql::tuning(rung).max_connections.to_string())(t(" connections"))
                </p>
            }
            Engine::Valkey => {
                @for mode in [Mode::Store, Mode::Cache] {
                    <p class="field-hint" data-when=(format!("valkey_mode={}", mode.as_str()))>
                        (t("Holds up to "))(megabytes(valkey::maxmemory(mode, rung)))
                    </p>
                }
            }
            _ => {
                <p class="field-hint">
                    <code>"shared_buffers"</code>" "
                    (format!("{} MB", postgres::tuning(rung).shared_buffers_mb))
                    " · "<code>"work_mem"</code>" "
                    (format!("{} MB", postgres::tuning(rung).work_mem_mb))
                    " · "(postgres::tuning(rung).max_connections.to_string())(t(" connections"))
                </p>
            }
        }
    }
}
