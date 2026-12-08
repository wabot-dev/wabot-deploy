//! A store's buckets, how to reach them, and the form that makes one.

use hypertext::prelude::*;

use crate::domain::entities::bucket::Bucket;
use crate::domain::entities::project::Project;
use crate::domain::entities::service::Service;
use crate::domain::policies::{garage, presets};
use crate::features::buckets::texts::t;
use crate::features::services::service_tabs_component::{service_tabs, ServicePlace};
use crate::infra::garage::Usage;
use crate::infra::node::memory::human;
use crate::shell::layouts::layout;

pub struct Buckets<'a> {
    pub project: &'a Project,
    pub service: &'a Service,
    pub may_deploy: bool,
    pub error: Option<&'a str>,
    pub endpoint: Option<&'a str>,
    /// What every bucket is a subdomain of.
    pub domain: Option<&'a str>,
    /// With what the running store says each one holds, when it answered.
    pub buckets: &'a [(Bucket, Option<Usage>)],
    pub reserved: u64,
    pub disk: Option<u64>,
    pub running: bool,
    /// The node running the store, when that is not this one: what each
    /// bucket holds is then what it last reported.
    pub runs_on: Option<&'a str>,
    /// Whether a backup here holds this store, or they are sent somewhere
    /// that might: otherwise a restore could only refuse.
    pub restorable: bool,
}

pub fn render<'a>(page: &'a Buckets<'a>) -> impl Renderable + 'a {
    let base = format!(
        "/projects/{}/services/{}/buckets",
        page.project.slug, page.service.slug
    );
    let store = format!(
        "/projects/{}/stores/{}",
        page.project.slug, page.service.slug
    );
    let endpoint = page.endpoint.unwrap_or("https://…");
    rsx! {
        (service_tabs(&page.project.slug, page.service, page.may_deploy, ServicePlace::Buckets))
        @if let Some(message) = &page.error {
            (layout::error_note(message))
        }

        <section class="card stack" id="connect">
            <p class="card-label">(t("How to reach it"))</p>
            <dl class="kv">
                <dt>(t("Endpoint"))</dt>
                <dd class="mono">(page.endpoint.unwrap_or("—"))</dd>
                @if let Some(node) = page.runs_on {
                    <dt>(t("Runs on"))</dt>
                    <dd class="mono">(node)</dd>
                }
                <dt>(t("Region"))</dt>
                <dd class="mono">(garage::REGION)</dd>
                @if let Some(domain) = page.domain {
                    <dt>(t("Each bucket"))</dt>
                    <dd class="mono">"<bucket>."(domain)</dd>
                }
            </dl>
            <p class="field-hint">(t("A client given the endpoint reaches a bucket either at its own name \
                 or as the first part of the path, whichever it builds — aws and boto3 build the path, \
                 the JavaScript SDK the name — and both work. It needs the endpoint and the region and \
                 nothing else:"))</p>
            <table>
                <tbody>
                    <tr><td>"aws"</td><td class="mono">"aws configure set region "(garage::REGION)"; aws s3 ls --endpoint-url "(endpoint)</td></tr>
                    <tr><td>"boto3"</td><td class="mono">"boto3.client(\"s3\", endpoint_url=\""(endpoint)"\", region_name=\""(garage::REGION)"\")"</td></tr>
                    <tr><td>"@aws-sdk/client-s3"</td><td class="mono">"new S3Client({ endpoint: \""(endpoint)"\", region: \""(garage::REGION)"\", requestChecksumCalculation: \"WHEN_REQUIRED\" })"</td></tr>
                    <tr><td>"rclone"</td><td class="mono">"provider = Other, endpoint = "(endpoint)", region = "(garage::REGION)</td></tr>
                </tbody>
            </table>
            <p class="field-hint">(t("Requests are signed with signature version 4 only. One signed the \
                 old way, version 2, is refused with Amazon's own answer: The authorization mechanism \
                 you have provided is not supported. boto3 presigns that way only in Amazon's oldest \
                 regions, us-east-1 among them; told this region, it signs with version 4 by itself. A \
                 request signed for another region is answered with this one: aws and boto3 sign it \
                 again by themselves, and any other client, or a presigned URL, is refused."))</p>
            <p class="field-hint">(t("The JavaScript SDK puts the checksum of an empty body into a \
                 presigned upload, so anything uploaded to it is refused as not matching. \
                 requestChecksumCalculation above is what stops it."))</p>
        </section>

        <section class="card stack" id="buckets">
            <div class="split">
                <p class="card-label">(t("Buckets"))</p>
                @if page.may_deploy && page.service.is_ours() {
                    <a class="btn btn-secondary" href=(format!("{store}/buckets/new"))>(t("Create bucket"))</a>
                }
            </div>
            @if let Some(disk) = page.disk {
                <p class="tile-detail">(t("Promised: "))(presets::size_field(page.reserved))" / "(presets::size_field(disk))</p>
            }
            @if let Some(node) = page.runs_on {
                @if page.running {
                    <p class="tile-detail">(t("What each bucket holds is what "))<span class="mono">(node)</span>(t(" last reported."))</p>
                } @else {
                    <p class="tile-detail"><span class="mono">(node)</span>(t(" has not reported what each bucket holds yet."))</p>
                }
            } @else if !page.running {
                <p class="tile-detail">(t("The store is not running, so what each bucket holds cannot \
                     be asked, and keys cannot be made."))</p>
            }
            @if page.buckets.is_empty() {
                <p class="tile-detail">(t("None yet. A bucket holds objects under keys, and is reached \
                     with a key of its own."))</p>
            } @else {
                <table>
                    <tbody>
                        @for (bucket, usage) in page.buckets {
                            <tr>
                                <td><a href=(format!("{base}/{}", bucket.name))>(bucket.name.as_str())</a></td>
                                <td class="tile-detail">(t("up to "))(presets::size_field(bucket.max_size))</td>
                                <td class="tile-detail">
                                    @if let Some(usage) = usage {
                                        (human(usage.bytes))" · "(usage.objects)(t(" objects"))
                                    }
                                </td>
                            </tr>
                        }
                    </tbody>
                </table>
            }
        </section>

        @if page.restorable {
            <div class="actions">
                <a class="btn btn-secondary" href=(format!("{store}/restore"))>(t("Restore into a copy"))</a>
            </div>
        }
    }
}
