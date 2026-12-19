use hypertext::prelude::*;

use crate::domain::values::allowlist::Allowlist;
use crate::domain::values::capability::Capability;
use crate::features::backups::node_backup_component;
use crate::features::dns::dns_response::DnsResponse;
use crate::features::dns::{dns_status_component, held_zones_component, own_names_component};
use crate::features::node::texts::t;
use crate::infra::backup::plan::{Attempt, Plan};
use crate::infra::backup::s3::Credentials;
use crate::infra::backup::Manifest;
use crate::infra::edge::policy::Policy;
use crate::infra::node::memory::Snapshot;
use crate::shell::components::node_certificate::{CertificateCells, CertificateState};
use crate::shell::components::node_header::{node_header, NodePlace};
use crate::shell::components::{
    allowlist_field, node_capabilities, node_certificate, node_settings_cards,
};
use crate::shell::layouts::layout;

/// The five things this machine can be told about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeTab {
    Domain,
    Allows,
    Access,
    Dns,
    Resources,
    Backup,
}

impl NodeTab {
    pub fn slug(self) -> &'static str {
        match self {
            NodeTab::Domain => "domain",
            NodeTab::Allows => "allows",
            NodeTab::Access => "access",
            NodeTab::Dns => "dns",
            NodeTab::Resources => "resources",
            NodeTab::Backup => "backup",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            // The domain is what somebody comes here for; its certificate
            // is the consequence of having one, and the card inside still
            // says so.
            NodeTab::Domain => t("Domain"),
            NodeTab::Allows => t("Capabilities"),
            NodeTab::Access => t("Who may connect"),
            NodeTab::Dns => t("DNS server"),
            NodeTab::Resources => t("Resources"),
            NodeTab::Backup => t("Backup"),
        }
    }

    pub fn all() -> [NodeTab; 6] {
        [
            NodeTab::Domain,
            NodeTab::Allows,
            NodeTab::Access,
            // Beside the switch that turns it on: what this node answers
            // as, and the zones it holds that are no project's here.
            NodeTab::Dns,
            NodeTab::Resources,
            // Last, because it is the one somebody sets up once and then
            // comes back to only to read: what the other three answer is
            // "what is this node", and this one answers "and what happens
            // if it is gone".
            NodeTab::Backup,
        ]
    }

    pub fn parse(slug: &str) -> Option<Self> {
        Self::all().into_iter().find(|tab| tab.slug() == slug)
    }

    pub fn path(self) -> String {
        format!("/node/{}", self.slug())
    }
}

/// One tab's worth, and **only** that tab's.
///
/// A single struct with every field would have been twenty of them, four
/// fifths unread on any given render — and the handler would still have
/// had to fetch them all to fill it in. The backup tab's own comment
/// already said why that is not free: reading the list is a `read_dir`
/// and a `manifest.json` per backup, which the domain tab has no use for
/// on a page somebody opens because their node is unwell.
pub enum Panel {
    Domain {
        cells: CertificateCells,
        state: CertificateState,
        policy: Policy,
        domain: Option<String>,
        /// What the DNS check said. **Not the page's error**: the card
        /// used to take the controller's whole query struct and render
        /// the error a second time, under the one at the top.
        checked: Option<String>,
        /// Whether a passkey was made for the current name.
        passkeys_here: bool,
    },
    Allows {
        /// Every capability there is, so the form cannot be missing one.
        provides: Vec<(Capability, bool)>,
        /// An address the world could dial, whatever this node has
        /// decided to do with it. The difference between "cannot" and
        /// "will not" is the whole of what the switch says.
        reachable: bool,
        owns: bool,
        /// What it would have to let go of to stop being an owner. Said
        /// on the form rather than only in the refusal: a constraint
        /// somebody reads before clicking is worth more than the same
        /// sentence after.
        owned: usize,
        /// Whether this machine runs stores of buckets.
        buckets: bool,
        /// Whether it answers agents, and whether Anthropic's addresses
        /// are let in to the paths an agent's client calls.
        agents: (bool, bool),
    },
    Access {
        console: Allowlist,
        registry: Allowlist,
        ssh: Allowlist,
        /// What `sshd -T` says it listens on.
        ssh_ports: Vec<u16>,
        /// Why the kernel's rules could not be written, the last time.
        refused: Option<String>,
    },
    Dns {
        dns: DnsResponse,
    },
    Resources {
        snapshot: Snapshot,
        reserves: (Option<u64>, Option<u32>),
        cores: u32,
        images_kept: Option<usize>,
    },
    Backup {
        plan: Plan,
        attempt: Attempt,
        taken: Vec<(std::path::PathBuf, Manifest)>,
        /// Read from the file, like everything else that asks — and only
        /// the key and the endpoint are rendered. The secret goes in and
        /// never comes back out.
        s3: Option<Credentials>,
        archiving: bool,
        /// What an empty destination means, spelled out as the path it
        /// actually is. A placeholder saying "the default" would leave
        /// somebody looking for a directory whose name they were never
        /// told.
        default_destination: String,
        /// The file the credential card writes, named on the card. A
        /// secret stored somewhere the operator cannot find is a secret
        /// they cannot remove.
        config_path: String,
        self_id: String,
        running: bool,
    },
}

pub struct NodeSettings<'a> {
    pub node: &'a crate::infra::network::Node,
    pub tab: NodeTab,
    pub panel: Panel,
    pub error: Option<&'a str>,
}

pub fn render<'a>(page: &'a NodeSettings<'a>) -> impl Renderable + 'a {
    rsx! {
        (node_header(page.node, NodePlace::Settings))

        // The sections of its settings, under the tabs of the node
        // itself: one URL each, so a section can be linked and read with
        // scripting off.
        <nav class="tabs" aria-label=(t("Settings"))>
            @for entry in NodeTab::all() {
                @if entry == page.tab {
                    <a href=(entry.path()) class="tab active"
                       aria-current="page">(entry.label())</a>
                } @else {
                    <a href=(entry.path()) class="tab">(entry.label())</a>
                }
            }
        </nav>

        @if let Some(message) = page.error {
            @if page.tab == NodeTab::Dns {
                (layout::error_note(crate::features::dns::texts::word(message)))
            } @else {
                (layout::error_note(message))
            }
        }
        @match &page.panel {
            Panel::Domain { cells, state, policy, domain, checked, passkeys_here } => {
                @if *passkeys_here {
                    <p class="note">(t("A new name leaves every passkey unusable, and their owners need a sign-in link."))</p>
                }
                (node_certificate::certificate_card(
                    cells, state, policy, domain.as_deref(), checked.as_deref()))
            }
            Panel::Allows { provides, reachable, owns, owned, buckets, agents } => {
                (node_capabilities::capabilities_card(provides, *reachable, *owns, *owned))
                <section class="stack" id="buckets">
                    <p class="card-label">(t("Buckets"))</p>
                    <form method="post" action="/node/buckets" class="card stack">
                        <label class="check">
                            @if *buckets {
                                <input type="checkbox" name="buckets" value="1" checked>
                            } @else {
                                <input type="checkbox" name="buckets" value="1">
                            }
                            (t("Run stores of buckets, which speak S3"))
                        </label>
                        // The licence is named on the switch, never only in
                        // the documentation: running the engine is the
                        // operator's decision, and this is where they make it.
                        <p class="field-hint">(t("Runs Garage, under the GNU AGPLv3. Turned off, running stores keep running but none can be started or created."))</p>
                        <div class="actions">
                            <button class="btn btn-secondary" type="submit">(t("Save"))</button>
                        </div>
                    </form>
                </section>
                <section class="stack" id="agents">
                    <p class="card-label">(t("Agents"))</p>
                    <form method="post" action="/node/agents" class="card stack">
                        <input type="hidden" name="from" value=(format!("{}#agents", NodeTab::Allows.path()))>
                        <label class="check">
                            @if agents.0 {
                                <input type="checkbox" name="agents" value="1" checked>
                            } @else {
                                <input type="checkbox" name="agents" value="1">
                            }
                            (t("Answer agents over MCP, at /mcp on every console"))
                        </label>
                        <p class="field-hint">(t("An agent holds nothing until a person grants it, one project at a time, and every project is closed to agents until an owner opens it."))</p>
                        <label class="check">
                            @if agents.1 {
                                <input type="checkbox" name="anthropic" value="1" checked>
                            } @else {
                                <input type="checkbox" name="anthropic" value="1">
                            }
                            (t("Let Anthropic's addresses reach it, for claude.ai"))
                        </label>
                        <p class="field-hint">(t("Only needed when a console's allowlist is closed: claude.ai calls from Anthropic, not from you. Every customer of theirs shares those addresses, so the token still decides."))</p>
                        <div class="actions">
                            <button class="btn btn-secondary" type="submit">(t("Save"))</button>
                        </div>
                    </form>
                </section>
            }
            Panel::Access { console, registry, ssh, ssh_ports, refused } => {
                <section class="stack" id="allowlists">
                    <p class="card-label">(t("Who may connect"))</p>
                    <form method="post" action="/node/allowlists" class="card stack">
                        @if let Some(reason) = refused {
                            <p class="note">(t("The kernel's rules could not be written, so SSH and \
                                 published ports are not guarded: "))<span class="mono">(reason)</span></p>
                        }
                        (allowlist_field::saved("console-allowlist", "console", t("This console"),
                            console))
                        <p class="field-hint">(t("It has to include the address you are on now. The network's nodes always get in."))</p>

                        (allowlist_field::saved("registry-allowlist", "registry",
                            t("The registry under this node's name"), registry))
                        <p class="field-hint">(t("Pushes and pulls. The network's nodes can always pull what they run."))</p>

                        (allowlist_field::saved("ssh-allowlist", "ssh", t("SSH"), ssh))
                        <p class="field-hint">(t("Its port, as sshd reports it: "))
                            <span class="mono">(ssh_ports.iter().map(u16::to_string).collect::<Vec<_>>().join(", "))</span></p>
                        <p class="field-hint">(t("Empty closes SSH. Locked out? On the machine's own terminal:"))</p>
                        <code class="mono">"wabot-deploy allowlist ssh everyone"</code>

                        (allowlist_field::always_let_in())
                        <div class="actions">
                            <button type="submit">(t("Save"))</button>
                        </div>
                    </form>
                </section>
            }
            Panel::Dns { dns } => {
                (dns_status_component::status_card(
                    dns.provides_dns, dns.addressed, dns.answering_any, &dns.listening))
                (own_names_component::names_card(dns))
                (held_zones_component::held_card(dns))
            }
            Panel::Resources { snapshot, reserves, cores, images_kept } => {
                (node_settings_cards::reserves_card(snapshot, *reserves, *cores))
                (crate::features::node::images_kept_component::images_kept_card(*images_kept))
            }
            Panel::Backup {
                plan, attempt, taken, s3, archiving, default_destination, config_path,
                self_id, running,
            } => {
                (node_backup_component::backup_card(plan, *archiving, default_destination))
                (node_backup_component::bucket_card(s3.as_ref(), config_path, plan))
                (node_backup_component::backup_state_card(plan, attempt, taken, self_id, *running))
            }
        }
    }
}
