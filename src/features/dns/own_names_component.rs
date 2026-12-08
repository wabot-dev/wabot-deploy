use hypertext::prelude::*;

use crate::features::dns::dns_response::DnsResponse;
use crate::features::dns::texts::t;

/// The names this node is listed under in every zone it answers for, and
/// whether each really leads here — a registrar accepts a name that leads
/// nowhere, and the domain then answers nothing.
pub fn names_card<'a>(dns: &'a DnsResponse) -> impl Renderable + 'a {
    rsx! {
        <section class="card stack">
            <p class="card-label">(t("The names this node answers as"))</p>
            @if dns.answers_as.is_empty() {
                <p class="tile-detail">(t("None yet: this node has no domain, and no name has been set for it."))</p>
            } @else {
                <table>
                    <tbody>
                        @for name in &dns.answers_as {
                            <tr>
                                <td><code>(&name.name)</code></td>
                                <td>
                                    @if name.addresses.is_empty() {
                                        <span class="badge badge-warning"><span class="dot dot-warning"></span>(t("Does not resolve yet"))</span>
                                    } @else if name.here {
                                        <span class="badge badge-success"><span class="dot dot-success"></span>(t("Points here"))</span>
                                        " "
                                        <span class="tile-detail">(name.addresses.join(", "))</span>
                                    } @else {
                                        <span class="badge badge-danger"><span class="dot dot-danger"></span>(t("Points elsewhere"))</span>
                                        " "
                                        <span class="tile-detail">(name.addresses.join(", "))</span>
                                    }
                                </td>
                            </tr>
                        }
                    </tbody>
                </table>
            }
            <form method="post" action="/node/dns/names" class="stack">
                <label for="name-servers">(t("Names"))</label>
                <textarea id="name-servers" name="names" rows="3" autocomplete="off" class="mono"
                          placeholder="ns1.example.com">(dns.declared.join("\n"))</textarea>
                <p class="field-hint">(t("One per line, like ns1.example.com. Each needs an A record to this node, or a glue record if its zone is here. Empty uses the node's domain."))</p>
                <div class="actions">
                    <button type="submit">(t("Save names"))</button>
                </div>
            </form>
        </section>
    }
}
