use hypertext::prelude::*;

use crate::domain::values::capability::Capability;
use crate::features::network::texts::t;
use crate::infra::network::Node;
use crate::shell::components::confirm::{confirm, Confirm};
use crate::shell::components::node_capabilities;
use crate::shell::components::node_header::{node_header, NodePlace};
use crate::shell::layouts::layout;

/// What this node decides about another one: what it will do for it,
/// whether it is in service, and whether it is listed at all.
///
/// That node's own settings are on its own console. A grant belongs to
/// the machine that made it.
pub struct RemoteNodeSettings<'a> {
    pub node: &'a Node,
    /// Every capability, so the form cannot be missing one.
    pub granted: &'a [(Capability, bool)],
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a RemoteNodeSettings<'a>) -> impl Renderable + 'a {
    let node = page.node;
    rsx! {
        (node_header(node, NodePlace::Settings))
        @if let Some(message) = page.error {
            (layout::error_note(message))
        }
        (node_capabilities::grants_card(node, page.granted))

        <section class="card stack">
            <p class="card-label">(t("Take it out of service"))</p>
            @if let Some(since) = node.draining_at {
                <p class="field-hint">(t("Draining since "))(layout::when(since))(t(". New copies go elsewhere. Moved ones stop there when that node next answers."))</p>
                <form method="post" action=(format!("/network/{}/drain", node.id))>
                    <input type="hidden" name="draining" value="off">
                    <button class="btn btn-ghost" type="submit">
                        (t("Put it back in service"))
                    </button>
                </form>
            } @else {
                <p class="field-hint">(t("Moves this node's copies to other nodes and places no more. Databases that accept writes and copies with volumes stay."))</p>
                <form method="post" action=(format!("/network/{}/drain", node.id))>
                    <input type="hidden" name="draining" value="on">
                    <button class="btn btn-ghost" type="submit">
                        (t("Drain"))
                    </button>
                </form>
            }
        </section>

        <section class="card stack">
            <p class="card-label">(t("Forget this node"))</p>
            <p class="field-hint">(t("Only here. The other node still takes instructions from this one until that is revoked there."))</p>
            <div>
                (confirm(Confirm {
                    action: &format!("/network/forget/{}", node.id),
                    label: t("Forget"),
                    subject: &node.name,
                    consequence: t("Listing it again needs a new token."),
                    ..Confirm::default()
                }))
            </div>
        </section>
    }
}
