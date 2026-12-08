use hypertext::prelude::*;

use crate::features::services::texts::{t, word};
use crate::shell::layouts::layout;

/// Whether a hostname can be served here, and what to say when not.
pub enum Https {
    /// The name this node would give it, and whether that name already
    /// resolves here.
    Offered {
        suggested: String,
        resolves: bool,
    },
    EdgeOff,
    NoDomain,
}

pub struct NewPortPage<'a> {
    pub action: &'a str,
    pub back: &'a str,
    pub https: &'a Https,
    /// Whether the reader may change the node, when that is what is missing.
    pub admin: bool,
    /// Whether this node never asks an authority for a certificate.
    pub acme_off: bool,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NewPortPage<'a>) -> impl Renderable + 'a {
    let form = wabot::ui::hypertext::island_bare("fields", form(page))
        .render()
        .into_inner();
    rsx! {
        <div class="stack-sm">
            <h1>(t("Add port"))</h1>
        </div>
        @if let Some(message) = page.error {
            (layout::error_note(word(message)))
        }
        (hypertext::Raw::dangerously_create(&form))
    }
}

fn form<'a>(page: &'a NewPortPage<'a>) -> impl Renderable + 'a {
    rsx! {
        <form method="post" action=(page.action) class="card stack">
            <label for="container_port">(t("Container port"))</label>
            <input id="container_port" name="container_port" type="number" autocomplete="off"
                   min="1" max="65535" placeholder="80" required autofocus>

            @match page.https {
                Https::Offered { suggested, resolves } => {
                    <label class="check">
                        <input type="checkbox" name="https" value="1">
                        (t("Serve over HTTPS at a hostname"))
                    </label>
                    <div class="stack" data-when="https">
                        <label for="hostname">(t("Hostname"))</label>
                        @if *resolves {
                            <input id="hostname" name="hostname" type="text" autocomplete="off"
                                   class="mono" value=(suggested) data-required-when="https">
                        } @else {
                            <input id="hostname" name="hostname" type="text" autocomplete="off"
                                   class="mono" placeholder="api.example.com"
                                   data-required-when="https">
                            <p class="field-hint">(t("It has to point at this node already."))</p>
                        }

                        <label for="renew_with">(t("Certificate"))</label>
                        <select id="renew_with" name="renew_with">
                            @if page.acme_off {
                                <option value="self_signed" selected>(t("Signed here"))</option>
                            } @else {
                                <option value="acme">(t("Let's Encrypt"))</option>
                                <option value="self_signed">(t("Signed here"))</option>
                            }
                            <option value="file">(t("Read from files on this node"))</option>
                        </select>
                        <div class="stack" data-when="renew_with=file">
                            <label for="cert_path">(t("Certificate file"))</label>
                            <input id="cert_path" name="cert_path" type="text" autocomplete="off"
                                   class="mono" placeholder="/etc/ssl/certs/site.pem"
                                   data-required-when="renew_with=file">
                            <label for="key_path">(t("Key file"))</label>
                            <input id="key_path" name="key_path" type="text" autocomplete="off"
                                   class="mono" placeholder="/etc/ssl/private/site.key"
                                   data-required-when="renew_with=file">
                        </div>
                    </div>
                }
                Https::EdgeOff => {
                    <label class="check">
                        <input type="checkbox" name="https" value="1" disabled>
                        (t("Serve over HTTPS at a hostname"))
                    </label>
                    <p class="field-hint">(t("No node on this network answers for hostnames: \
                         this one has that turned off in its capabilities."))</p>
                    @if page.admin {
                        <div><a class="btn btn-secondary btn-sm" href="/node/allows">(t("Open its capabilities"))</a></div>
                    } @else {
                        <p class="field-hint">(t("Ask whoever runs this node to turn it on."))</p>
                    }
                }
                Https::NoDomain => {
                    <label class="check">
                        <input type="checkbox" name="https" value="1" disabled>
                        (t("Serve over HTTPS at a hostname"))
                    </label>
                    <p class="field-hint">(t("This node needs a domain first."))</p>
                    @if page.admin {
                        <div><a class="btn btn-secondary btn-sm" href="/node/domain">(t("Set the node's domain"))</a></div>
                    } @else {
                        <p class="field-hint">(t("Ask whoever runs this node to set one."))</p>
                    }
                }
            }

            <label class="check">
                <input type="checkbox" name="publish" value="1">
                (t("Publish on the node's public address (raw TCP)"))
            </label>
            <p class="field-hint" data-when="publish">(t("The node picks the outside port. Who may \
                 connect decides who reaches it."))</p>

            <div class="actions">
                <button type="submit">(t("Add port"))</button>
                <a class="btn btn-ghost" href=(page.back)>(t("Cancel"))</a>
            </div>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(https: Https, acme_off: bool) -> String {
        render(&NewPortPage {
            action: "/add",
            back: "/back",
            https: &https,
            admin: true,
            acme_off,
            error: None,
        })
        .render()
        .into_inner()
    }

    fn offered(resolves: bool) -> Https {
        Https::Offered {
            suggested: "web.shop.node.example".into(),
            resolves,
        }
    }

    /// A new hostname starts with a certificate this node will get.
    ///
    /// **Shipped otherwise**: the select fell to its first option, Let's
    /// Encrypt, on a node with ACME off — a certificate nothing would ever
    /// order. Found on a VM node installed with `--self-signed`.
    #[test]
    fn a_node_that_asks_no_authority_starts_a_hostname_on_its_own() {
        let off = drawn(offered(true), true);
        assert!(off.contains(r#"<option value="self_signed" selected>"#));
        assert!(!off.contains(r#"value="acme""#), "{off}");
        assert!(!drawn(offered(true), false).contains(" selected>"));
    }

    #[test]
    fn a_name_is_suggested_only_when_it_resolves_here() {
        assert!(drawn(offered(true), false).contains(r#"value="web.shop.node.example""#));
        let unresolved = drawn(offered(false), false);
        assert!(
            !unresolved.contains("web.shop.node.example"),
            "{unresolved}"
        );
    }

    #[test]
    fn a_node_that_cannot_serve_a_name_asks_for_none() {
        for https in [Https::EdgeOff, Https::NoDomain] {
            let html = drawn(https, false);
            assert!(!html.contains(r#"name="hostname""#), "{html}");
            assert!(!html.contains(r#"name="renew_with""#), "{html}");
        }
    }
}
