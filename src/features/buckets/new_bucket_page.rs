use hypertext::prelude::*;

use crate::domain::policies::presets;
use crate::features::buckets::texts::t;
use crate::shell::layouts::layout;

pub struct NewBucketPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    /// What every bucket of the store is a subdomain of.
    pub domain: Option<&'a str>,
    /// What the store's disk has left to promise.
    pub left: Option<u64>,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewBucketPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <h1>(t("Create bucket"))</h1>
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        <form method="post" action=(page.action) class="card stack">
            <label for="bucket-name">(t("Name"))</label>
            @if let Some(domain) = page.domain {
                <div class="name-under">
                    <input id="bucket-name" name="name" type="text" autocomplete="off"
                           class="mono" required autofocus placeholder="uploads">
                    <span class="suffix">"."(domain)</span>
                </div>
                <p class="field-hint">(t("That address has to point where the store's does. One \
                     record covers every bucket: "))<span class="mono">"*."(domain)</span></p>
            } @else {
                <input id="bucket-name" name="name" type="text" autocomplete="off" class="mono"
                       required autofocus placeholder="uploads">
            }

            <label for="bucket-size">(t("Holds up to"))</label>
            <input id="bucket-size" name="max_size" type="text" autocomplete="off" required
                   placeholder="5 GB">
            @if let Some(left) = page.left {
                <p class="field-hint">(t("Left on this store's disk: "))(presets::size_field(left))</p>
            }

            <div class="actions">
                <button type="submit">(t("Create bucket"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}
