//! One bucket: what it holds, its keys, and its rules.

use hypertext::prelude::*;

use crate::domain::entities::bucket::Bucket;
use crate::domain::entities::bucket_key::{Access, BucketKey};
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::domain::policies::presets;
use crate::features::buckets::texts::t;
use crate::features::services::service_tabs_component::{service_tabs, ServicePlace};
use crate::infra::garage::Usage;
use crate::infra::node::memory::human;
use crate::shell::components::confirm::{confirm, Confirm};
use crate::shell::layouts::layout;

pub struct BucketView<'a> {
    pub project: &'a Project,
    pub service: &'a Service,
    pub bucket: &'a Bucket,
    pub keys: &'a [BucketKey],
    pub usage: Option<&'a Usage>,
    /// The node running the store, when that is not this one.
    pub runs_on: Option<&'a str>,
    /// Its own name when it has one, and the path under the store's
    /// otherwise: a bucket made before buckets had names.
    pub address: Option<&'a str>,
    pub own_name: bool,
    /// A name of its own a public bucket is also read at.
    pub also_at: Option<&'a str>,
    pub may_deploy: bool,
    pub error: Option<&'a str>,
}

fn access_label(access: Access) -> &'static str {
    match access {
        Access::ReadWrite => t("Reads and writes"),
        Access::ReadOnly => t("Reads only"),
    }
}

fn days(value: Option<u32>) -> String {
    value.map(|days| days.to_string()).unwrap_or_default()
}

pub fn render<'a>(page: &'a BucketView<'a>) -> impl Renderable + 'a {
    let bucket = page.bucket;
    let here = format!(
        "/projects/{}/services/{}/buckets/{}",
        page.project.slug, page.service.slug, bucket.name
    );
    let editable = page.may_deploy && page.service.is_ours();
    let origins = bucket
        .cors_origins
        .iter()
        .map(|origin| origin.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    rsx! {
        (service_tabs(&page.project.slug, page.service, page.may_deploy, ServicePlace::Buckets))
        @if let Some(message) = &page.error {
            (layout::error_note(message))
        }

        <section class="card stack" id="bucket">
            <div class="split">
                <h2>(bucket.name.as_str())</h2>
                <a class="btn btn-ghost btn-sm"
                   href=(format!("/projects/{}/services/{}/buckets", page.project.slug, page.service.slug))>
                    (t("All buckets"))
                </a>
            </div>
            <dl class="kv">
                @if let Some(address) = page.address {
                    <dt>(t("Address"))</dt>
                    <dd class="mono">(address)</dd>
                }
                <dt>(t("Holds up to"))</dt>
                <dd>(presets::size_field(bucket.max_size))</dd>
                @if let Some(usage) = page.usage {
                    <dt>(t("Holds"))</dt>
                    <dd>(human(usage.bytes))" · "(usage.objects)(t(" objects"))</dd>
                    <dt>(t("Unfinished uploads"))</dt>
                    <dd>(usage.unfinished_uploads)</dd>
                }
            </dl>
            @match (page.usage.is_some(), page.runs_on) {
                (true, Some(node)) => {
                    <p class="tile-detail">(t("What it holds is what "))<span class="mono">(node)</span>(t(" last reported."))</p>
                }
                (false, Some(node)) => {
                    <p class="tile-detail"><span class="mono">(node)</span>(t(" has not reported what it holds yet."))</p>
                }
                (false, None) => {
                    <p class="tile-detail">(t("The store is not running, so what it holds cannot be asked."))</p>
                }
                (true, None) => {}
            }
        </section>

        <section class="card stack" id="keys">
            <div class="split">
                <p class="card-label">(t("Keys"))</p>
                @if editable {
                    <a class="btn btn-secondary" href=(format!("{here}/keys/new"))>(t("Create key"))</a>
                }
            </div>
            @if page.keys.is_empty() {
                <p class="tile-detail">(t("None. A key opens only this bucket."))</p>
            } @else {
                <table>
                    <tbody>
                        @for key in page.keys {
                            <tr>
                                <td>(&key.name)</td>
                                <td class="mono">(&key.access_key_id)</td>
                                <td class="tile-detail">(access_label(key.access))</td>
                                <td>
                                    @if editable {
                                        (confirm(Confirm {
                                            action: &format!("{here}/keys/{}/revoke", key.id),
                                            label: t("Revoke"),
                                            subject: &key.name,
                                            consequence: t("Whatever uses it stops reaching the bucket. It cannot be undone."),
                                            ..Confirm::default()
                                        }))
                                    }
                                </td>
                            </tr>
                        }
                    </tbody>
                </table>
            }
        </section>

        <section class="card stack" id="public">
            <p class="card-label">(t("Public read"))</p>
            @if bucket.public {
                <dl class="kv">
                    @if let Some(address) = page.address.filter(|_| page.own_name) {
                        <dt>(t("Read at"))</dt>
                        <dd class="mono">(address)"/<key>"</dd>
                    }
                    @if let Some(also) = page.also_at {
                        <dt>(t("And at"))</dt>
                        <dd class="mono">(also)"/<key>"</dd>
                    }
                </dl>
                <p class="tile-detail">(t("Anyone can read its objects, but not list them. A path ending in / answers its index.html."))</p>
                @if editable {
                    <form method="post" action=(format!("{here}/private"))>
                        <button class="btn btn-secondary" type="submit">(t("Make private"))</button>
                    </form>
                }
            } @else {
                <p class="tile-detail">(t("Private: every request is signed with one of its keys."))</p>
                @if editable {
                    <form method="post" action=(format!("{here}/public")) class="stack">
                        <label for="public-name">(t("Also at a name of your own"))</label>
                        <input id="public-name" name="hostname" type="text" autocomplete="off"
                               class="mono" placeholder="cdn.example.com">
                        <p class="field-hint">(t("A second, read-only address for the same objects. It has to point at this node."))</p>
                        <div class="actions">
                            <button class="btn btn-secondary" type="submit">(t("Make public"))</button>
                        </div>
                    </form>
                }
            }
        </section>

        @if editable {
            <section class="card stack" id="rules">
                <p class="card-label">(t("Rules"))</p>
                <form method="post" action=(format!("{here}/rules")) class="stack">
                    <label for="max-size">(t("Holds up to"))</label>
                    <input id="max-size" name="max_size" type="text" autocomplete="off" required
                           value=(presets::size_field(bucket.max_size))>
                    <p class="field-hint">(t("Writes past it are refused. Together, buckets have to fit the store's disk."))</p>

                    <label for="cors">(t("Pages that may reach it from a browser"))</label>
                    <textarea id="cors" name="cors_origins" rows="3" class="mono" autocomplete="off"
                              placeholder="https://app.example.com">(origins)</textarea>
                    <p class="field-hint">(t("Pages that use it from a browser, one per line: https://app.example.com, https://*.example.com or *."))</p>

                    <label for="expire">(t("Delete objects after, in days"))</label>
                    <input id="expire" name="expire_days" type="text" inputmode="numeric"
                           autocomplete="off" value=(days(bucket.expire_days))>
                    <label for="abort">(t("Abandon unfinished uploads after, in days"))</label>
                    <input id="abort" name="abort_uploads_days" type="text" inputmode="numeric"
                           autocomplete="off" value=(days(bucket.abort_uploads_days))>
                    <p class="field-hint">(t("Empty is never. Checked once a day, at midnight UTC."))</p>
                    <div class="actions">
                        <button class="btn btn-secondary" type="submit">(t("Save"))</button>
                    </div>
                </form>
            </section>

            <section class="card stack" id="delete">
                <p class="card-label">(t("Danger zone"))</p>
                <p class="tile-detail">(t("Only an empty bucket can be deleted. Its keys go with it."))</p>
                <form method="post" action=(format!("{here}/delete")) class="stack">
                    <label for="confirm">(t("Type the name to confirm: "))(bucket.name.as_str())</label>
                    <input id="confirm" name="confirm" type="text" autocomplete="off"
                           class="mono" required placeholder=(bucket.name.as_str())>
                    <button class="btn btn-danger" type="submit">(t("Delete bucket"))</button>
                </form>
            </section>
        }
    }
}
