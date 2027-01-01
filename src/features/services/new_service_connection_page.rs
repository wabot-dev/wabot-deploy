use hypertext::prelude::*;

use crate::domain::entities::database_user::Access;
use crate::features::services::texts::{t, word};
use crate::shell::layouts::layout;

/// A database or a bucket of the project that may be connected to. The
/// value is what the form posts: a slug, or a store and its bucket.
pub struct Offered {
    pub value: String,
    pub label: String,
}

pub struct NewConnectionPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub offered: &'a [Offered],
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewConnectionPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <div class="stack-sm">
            <h1>(t("Connect"))</h1>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(word(message)))
        }
        @if page.offered.is_empty() {
            <p class="tile-detail">(t("This project has no database and no bucket to connect to."))</p>
            <div class="actions">
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        } @else {
            <form method="post" action=(page.action) class="card stack">
                <label for="connection-to">(t("To"))</label>
                <select id="connection-to" name="to" required autofocus>
                    @for held in page.offered {
                        <option value=(&held.value)>(&held.label)</option>
                    }
                </select>

                <label for="connection-access">(t("It may"))</label>
                <select id="connection-access" name="access">
                    @for access in Access::OFFERED {
                        @if access == Access::Write {
                            <option value=(access.as_str()) selected>(t(access.label()))</option>
                        } @else {
                            <option value=(access.as_str())>(t(access.label()))</option>
                        }
                    }
                </select>

                <label for="connection-variables">(t("Variables"))</label>
                <textarea id="connection-variables" name="variables" autocomplete="off" rows="4"
                          class="mono whole-lines" required
                          placeholder="DATABASE_URL=url"></textarea>
                <p class="field-hint">(t("A database: url, url-read, host, port, user, password, \
                     database. A bucket: endpoint, region, bucket, access-key, secret-key."))</p>

                <div class="actions">
                    <button type="submit">(t("Connect"))</button>
                    <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
                </div>
            </form>
        }
    }
}
