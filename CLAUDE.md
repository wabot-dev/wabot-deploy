# wabot-deploy

A single-node container platform: one binary that installs itself on a
Linux box, terminates TLS, receives images, runs containers and updates
itself. Read [`README.md`](README.md) for what it does and
[`docs/architecture.md`](docs/architecture.md) for why it is built this
way — §10 there is the record of what went wrong and what it taught.

**[`docs/architecture-rules.md`](docs/architecture-rules.md) governs how
new code is shaped.** Read it before writing any. This file is the rest:
the gate, the conventions, and how to work on a node.

## The gate

```sh
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

All three, before saying anything is done. CI runs the same three, and
so does the release workflow — a tag can point at a commit CI never saw.

They are only the same three if the compiler is the same one.
`rust-toolchain.toml` names a **version**, not `stable`: it used to say
`stable` and claim to pin, and every machine resolved that to whatever
it had while CI installed the newest on every run. A lint added between
two releases then fails the gate on CI having passed it locally. Raising
it is a deliberate edit — change the number, run the three, fix what the
newer compiler found.

`protoc` must be installed: `containerd-client` generates its gRPC
bindings in a build script.

## The architecture rules

Twelve, written in full with their costs in
[`docs/architecture-rules.md`](docs/architecture-rules.md). They are
about **the shape of this software**. How the network of nodes is put
together is a separate subject with its own documents — see "The
network and the databases" below.

1. **One use case per file, named for who does what.** Five actors:
   `node_user_`, `tenant_user_`, `guest_`, `remote_node_` and `agent_`,
   which is always somebody's (`docs/mcp.md`). The CLI's
   verbs are not use cases: each is the terminal's door in `src/cli`.
   In its feature's folder, with the actor in the filename, because a
   directory carrying the actor would leave the file called
   `create_project.rs`.
2. **A command has one body and two doors** — synchronous is calling
   `run`, asynchronous is a `#[command_handler]` calling the same `run`.
   **One synchronous caller means there is no command**: the body goes
   in the use case.
3. **Authorisation is per actor, and it is roles.** `authz::node_user`,
   `authz::tenant_user`. The **use case** checks whether the target is
   theirs; the command trusts.
4. **A command returns success or a reason, and nothing else.**
5. **Controllers are thin; a page is a file.** A controller reads the
   form, calls the use case, redirects. A `…_page.rs` renders.
6. **Zero comments** unless the comment explains *why it was done this
   way*. This supersedes the older habit of matching a file's comment
   density: new code carries none, and a file being refactored loses the
   ones that only restate it.
7. **Persistence answers about the data, never about who is asking.**
   The test is not "does it take an actor" but *could two callers
   legitimately disagree?* — an invariant belongs beside the `INSERT`,
   authorisation belongs in the use case.
8. **A button says it is working, and the page does not move.** Actions
   run over `fetch`, the button disables and reports, and nothing
   reloads or scrolls. **It never changes size** — the mark is drawn
   over the label, not after it — and an **icon-only button gets no
   mark at all**, because it has no label for one to replace.
   See "The framework's client runtime does the updating".
9. **A use case takes a request and hands back a response.** Both sit
   beside it in its feature, named for their files —
   `CreateDatabaseRequest` in `create_database_request.rs` — and the
   controller is what builds the request, so it arrives with its shape
   already right. The form's own spelling stops
   there: an unticked checkbox sends nothing, and a use case that knew
   `accept-host` would be one only a browser could call.
10. **One controller per file, named for what it is.**
   `<Subject><Kind>Controller` in `<subject>_<kind>_controller.rs`.
   Splitting them is what shows you what two controllers shared, and
   every one of those turned out to be in the wrong place.
11. **A feature is a folder.** `src/features/<feature>/` holds its use
   cases, commands, requests, responses, controllers, pages, components
   and `texts.rs`, and the filename says which: an actor prefix, or
   `_command`, `_request`, `_response`, `_controller`, `_tools`, `_page`,
   `_component`. A layer directory says what a file is; the question
   somebody arrives with is where the thing they are changing lives.
   The guards read a file's kind off its name (`crate::tree`), so a file
   whose name says nothing fails.
12. **Six rooms, and every import points inward.** `domain` ←
   `infra` ← `shell` ← `features` ← `web` ← `cli`: each imports only
   what is beneath it, so a feature never imports the web, and the
   shell — what doors are built with — knows no feature. Inside a feature, a use
   case, command, request or response never imports a door or the shell
   — except the words. `tree::every_import_points_inward` reads every
   file and allows no exceptions.

Where the tree stands: `src/` is the six rooms of rule 12 and nothing
else but `main.rs` and the test-only `tree.rs`. Every feature is a
folder under `src/features` — `access`, `account`, `agents`, `backups`, `buckets`,
`databases`, `dns`, `network`, `node`, `organisations`, `people`,
`projects`, `services` and `updates`. Every use case's two ends are a
request and a response, no controller draws, and no import points
outward.
`services/service_rest_controller.rs` is still 5,400 lines, tests
included. No `remote_node_` use case exists yet: a remote node's
errands are carried out in `infra::network::collect`.

## The framework is ours

This is built on [wabot-rust](https://crates.io/crates/wabot), which we
own. When something is missing, the question is not "how do I work
around this" but **"is this a generic capability the framework lacks, or
is it wabot-deploy's own?"** If the first, it goes upstream and every
wabot app inherits it — that is how `#[raw]`, TLS, SQLite, cooperative
cancellation, `#[patch]`/`#[head]` and boosted form submission got
there.

The checkout lives at `../../framework/wabot-rust`. Changes there need
their own tests, a version bump and a publish before this repo can use
them; `Cargo.toml` depends on the published crate, not a path.

**Bump the crate that changed, not the workspace.** Every crate there
reads `version.workspace = true`, and two do not:
`wabot-feature-rest-controller` and `wabot-feature-ui-controller` carry
their own, with a comment saying why. `[workspace.dependencies]` asks
for `0.2.0`, which cargo reads as `>=0.2.0, <0.3.0`, so a `0.2.1` is
picked up by the already-published `wabot` without republishing it —
and publishing the workspace to ship one file would put twenty versions
on crates.io identical to their predecessors.

Before publishing one, run `cargo package -p <crate>`: it compiles the
tarball against the **published** dependencies, which is the only proof
it will build for anybody else.

**Both repositories pin the same compiler**, and that is the point of
pinning. wabot-rust said `channel = "stable"` until 2026-08-30 — the
hazard described above, in the repo that had it — and had drifted far
enough that `cargo clippy --workspace` failed on ten lints nobody
introduced. It is `1.97.0` in both now, so a lint cannot pass here and
fail there. Raising it is a deliberate edit **in both**.

Its MSRV was a lie too: `rust-version` said 1.75 while the code needed
1.82. It is right in the tree; the crates already on crates.io still
advertise 1.75, which the next publish of each carries.

## Conventions the code already follows

**Tests state a claim, not the implementation.** Name them as sentences
(`a_stale_run_does_not_block_the_next_one`). A test that restates the
body of the function it tests passes forever and catches nothing — that
happened here once, and CI caught the drift. When a test guards against
a bug that shipped, say so in a doc comment on the test.

**A guard that names its inputs is right until somebody adds an input.**
It has cost this project five times. A scan reads a directory rather
than a list of files; a rule is expressed as a layering fact rather than
an allow-list. And a guard nobody has seen fail is not known to work —
reintroduce the fault, watch it go red, put it back.

**Verify against the node, not against the model in your head.** Almost
every hard bug in this project was invisible locally: the mount
namespace, the CNI teardown, the HTTP/2 downgrade, the staging
certificate that looked fine. If a change touches containerd, systemd,
CNI or ACME, it is not verified until it ran on a real node.

**And a test cannot see what one node knows about another.** In a test
both ends are one database and the rows are the ones the test wrote, so
nothing exercises the thing that has caused nearly every networked bug
here — *derived state that nothing recomputes when its input arrives
over the network*.

**A test does not touch the machine.** Run as root on the VM node, the
suite once left all of this behind:

- `wabot0` up with a test's key and peers;
- interfaces named for test copies on two real projects' bridges, with
  addresses from those projects' ranges and masquerade rules of their own;
- a container in the node's containerd;
- files in the node's own directory.

Every one of those calls fails quietly for anyone but root, which is why
nobody had seen it, and each later run added more. Each boundary refuses
under `cfg!(test)` now:

- the overlay's netlink, `tunnel::apply`;
- every program `runtime::network` runs;
- `Containerd::connect`;
- the guard's cgroup and the node's own OOM score, `runtime::guard`;
- a running container's own cgroup, `runtime::ceiling`;
- `Config::default()`'s data directory, which is under `/dev/null`.

The firewall is armed instead, because the recovery verb needs it outside
`serve`. Anything new that reaches the machine needs the same.
`scripts/vm.sh suite` is how to know: it runs the tests as root on the VM
node, says what they changed, and it should be nothing.

**Nor does a test's verdict depend on the machine it runs on.** The
node's memory reads as unknown under `cfg!(test)`
(`deploy::measured_total`): a laptop cannot read its meters and admitted
everything, the 512 MB VM refused, and the same suite failed three tests
there — forty-six once every service was born with a ceiling.

**The ledger records; it does not decide.** Install steps are
convergent — each one asks about the thing, not about the history. This
rule was learned three times, and a fourth outside `install`:
`restore-node` refused to run while the node was up by asking
`is_active`, and `rc-service stop` returns `[ ok ]` with `status:
stopped` while the daemon drains for another seven seconds. It asks the
process table now. A service manager's answer is a ledger entry like any
other.

**A boolean attribute is written by branching, not by a value.** `rsx!`
renders `hidden=(false)` as `hidden="false"`, and HTML reads `hidden`,
`disabled`, `checked` and `selected` by *presence* — so that hides,
disables, checks and selects. Write `@if cond { <el attr> } @else { <el> }`.
This was wrong in four places at once, and each was invisible: a button
that appeared a second late, a checkbox that always read on, a selector
naming the wrong project.

**Errors are values somebody can act on.** A failure that only reaches
the journal is a failure nobody sees: put the reason where the person
looking for it will be (the run row, the service row, `doctor`, the
page).

**The server draws every page, and a form may need JavaScript.** Decided
by Jorge on 2026-12-07. "The console works without JavaScript" was the
rule until then, because somebody opens this console when the node is
unhealthy — but the same node serves the page and the script, so a node
that can send one can send the other, and every form paid for it by
showing every field whatever had been chosen. Four things still work with
scripting off, because they are the way back in: signing in, `/status`, a
log, and starting or stopping a service.

**The framework's client runtime does the updating.** `/_wabot/client.js`
comes with the `ui-hypertext` feature and every page loads it. A click, a
submit and a page that keeps itself up to date are one thing to it: it
asks for the page and changes in place **what differs between the
server's last answer and this one**. What the browser changed on its own
stays — a field half typed, an open panel, what an island added.

- **A page about something that changes on its own calls
  `layout::live()`**, and is drawn again every two seconds while somebody
  looks at it. There is no stream, no cell with an id to write into, and
  no element rendered empty so that a script has somewhere to write. Three
  of those existed, each a second spelling of a page, and a state that
  needed new markup never arrived.
- **A page that shows something once never calls it** — a secret, the
  terms of a token: the second drawing has none.
- **What a live page reads has to be cheap.** A directory walk goes
  through `disk::Lately`, how busy the machine is through
  `ConsoleState::busy`, and anything asked of the internet through
  something that keeps its refusals too.
- A stream is for what is not a page: a log that grows, and the dot on
  the account's icon.
- A `<script>` inside a view **never runs**, and a listener attached once
  at load belongs to an element an update may replace.

So client behaviour goes through `wabot.island(id, mount)` and a
`<wabot-island>` host, which the runtime mounts when the host arrives and
tears down when it leaves. `assets/console.js` registers eight: `go`,
`fields`, `copy`, `logs-live`, `stability`, `passkey`, `countdown` and
`account-live`. Prefer declarative — the markup carries `data-when` /
`data-required-when`, so a new dependent field is an attribute rather
than another script.

Preact is available through `wabot-ui-bundler`, and deliberately unused:
it is a build dependency wanting Node and esbuild, and `deploy.sh`
builds *on* a one-core node. Reach for it when something needs real
component state — nothing here does yet.

An island may **hide what is irrelevant** and **add a constraint the
server already imposes**. It redraws nothing: the server does. A rule the
browser enforces is a courtesy; the check that counts is on the POST.

## Two languages

The console reads in English or Spanish, chosen by a toggle beside the
theme and stored on the account. Three rules, and the tests enforce all
three:

**The English text is the key.** `t("Add a port")` returns the Spanish,
or the English back when there is none. Symbolic keys would mean reading
a table to find out what a page says. The cost is that changing a word
orphans its translation — which is the right way round, because an
orphan renders a page somebody can still use, and
`every_string_the_console_asks_for_is_translated` names it by hand.

**The language is scoped around the render, not threaded through it.** A
`Language` parameter on every view, card and row would be hundreds of
signatures carrying it to the leaves. A task-local was the obvious shape
and cannot work: the middleware that knows the account returns *before*
the handler runs, so it has no future to wrap. Each view ends in one
`rsx!{…}.render()` with no `await` inside, so a thread-local set for
exactly that call cannot be seen by another request.

**Commands are not prose.** `docker login`, `wabot-deploy join` and
their arguments render without `t()`: they are pasted into a terminal,
and a terminal does not speak Spanish. The sentence around a command is
translated; the command is not. The same goes for hostnames, ids, image
names, slugs, and the words containerd uses for a container's state.

`doctor` is not translated at all. It runs on a terminal and prints what
somebody pastes into an issue.

## Design

The console follows the Wabot design system: no borders, no shadows, no
hover state changes, primary actions are black, brand orange is for
highlights only, sentence case, no emoji as iconography. Status is a
coloured dot plus a word.

**Everything is a thing, and a thing has a page with tabs.** The rail
says what kinds there are, the list beside it says which ones, and the
page is the one somebody chose — Overview first, Settings last. The
header holds a field that goes to a thing by name and nothing that
navigates. There is no settings area: this machine's are a tab of its
own page among the nodes, at `/node`, which names nobody and so is the
same address on every machine. A new page takes its frame from
`Frame::load` with the section it is in, and a new kind of thing gets
its tabs from `shell::components::object_tabs`. The reasoning, the map
from every old path and what is still open:
[`docs/navigation.md`](docs/navigation.md).

**A thing is made on a page of its own, and the form shows what is
needed.** The list has the button, the form is at `…/new`, and a refusal
goes back there. It asks first what decides the rest; a field or a hint
only some answers need carries `data-when`, inside a `fields` island.

**A red button asks first**, through `shell::components::confirm`, and
what holds other things asks for its name to be typed.

**`assets/wabot.css` is ours.** It came down here so a node never needs
a CDN, and *that is also what makes it the place to correct*. Nothing
syncs it back — no script, no build step, no CI job touches it — so the
comment that used to say a sync would silently take a fix away was
describing a hazard this repository does not have. Six corrections
lived in `layout.rs` because of it, restated at a specificity that
could win, and one of them was a *patch for a cause* sitting two
hundred lines from the cause.

So: what a token **is** goes in `assets/wabot.css`, beside the value it
replaces, under a `CORRECTED` comment saying what was wrong and what it
measured. Page CSS — the shell, the meter, the cards, the button states
rule 8 defines, anything this console invented — goes in
`assets/console.css`. The split is the thing, not the file's provenance.

Three tests read the stylesheet directly rather than a copy of it:
`the_two_dark_palettes_agree`, because dark is written twice and CSS
cannot make a media query set an attribute;
`a_classed_submit_is_not_the_primary_button`, because
`button[type='submit']` outranks every `.btn-*` variant and takes them
all with it; and `no_class_has_a_property_set_by_two_of_its_rules`,
because every class is global and a new one under a name already taken
restyles pages nobody was looking at — v0.46.1's `.tile` for a passkey
collapsed the cards of Projects, Organisations and Nodes.

**And anything visual has to be looked at by somebody.** Without a
session the console answers 302, so four UI faults in one afternoon — a
repeated word, a hard-to-hit control, a misaligned icon, a password
manager hijacking a field — were all found by Jorge and none by the
tests. Never fabricate a session or a token in the node's database to
test a page; ask for the click. (`wabot-deploy sign-in-link <username>`
exists for the operator locked out of their own node — that is recovery,
not a way to conjure a session.)

## Working locally

```sh
scripts/dev.sh                           # https://localhost:8443, installs on the first run
scripts/dev.sh --reset                   # throw the local node away
```

For console work. Pages, sessions, the registry and the database are
the real ones; containerd is not there, so every service reads
`unknown` and nothing deploys. Everything above the runtime is what a
node runs, and it comes up in seconds.

State lives in `.dev/`, which is gitignored — deleting it is the reset.
The certificate is self-signed, so the browser warns once; trust
`.dev/data/certs/local-ca.crt` to stop it. ACME is off by default here
(`WABOT_DEPLOY_ACME_DISABLED`), because a laptop that sets a domain
would otherwise place real orders and production locks the account out
after five failures.

This is not the verification step. Containerd, systemd, CNI and ACME
still have to run on a node — see the rule below.

## Testing on a node of your own

```sh
scripts/vm.sh up          # an Alpine VM under Lima, this machine's architecture
scripts/vm.sh deploy      # build for it; `install --self-signed` the first time, replace after
scripts/vm.sh root …      # a root shell, or one command as root
scripts/vm.sh suite       # the tests as root on the node, and what they changed on it
scripts/vm.sh reset       # throw it away
WABOT_VM=wabot-dev-2 scripts/vm.sh …   # a second node, on https://127.0.0.1:9444
```

**This is how features are tested now**: a whole node — OpenRC,
containerd, CNI, the registry a push lands in — on
`https://localhost:9443`, with ACME off. Each VM has 512 MB, the smallest
machine somebody would rent, and the two share Lima's `user-v2` network:
they reach each other as `lima-wabot-dev.internal` and
`lima-wabot-dev-2.internal`. Run the user's actions against
it as a browser would, with a session made through `/setup` and the
token `install` prints; push with `skopeo` inside the VM. Names resolve
through the VM's `/etc/hosts`, which is what a private network's DNS
would be. `scripts/vm_console.py` is that browser — scripting off, every
form read off its page — and `docs/vm-walk.md` §7 is how the last walk
set the VM up, including the trap that reached Let's Encrypt.

It found more than twenty breaks in its first afternoon, none of them
visible to the tests, and most were the same thing: a sentence or a form
saying something the machine did not agree with.

**The two VMs join each other** (since 2026-11-20): set `wabot-dev`'s
domain to `lima-wabot-dev.internal`, mint a token there, spend it on
`wabot-dev-2`. The token pins `wabot-dev`'s own CA, which is what lets a
node with no public certificate enrol anybody. `wabot-dev-2`'s console
answers only `Host: localhost` once it has routes, so drive it with
`WABOT_VM_URL=https://127.0.0.1:9444 WABOT_VM_JARS=~/.cache/wabot-vm-console-2
WABOT_VM_HOST=localhost`.

One thing it cannot do: on an Apple machine the VM is aarch64, which no
release builds for, so the updates page reads "no build here" for every
one — which is true. ACME is a real node's to verify, never the VM's.

## Working on the node

```sh
scripts/cross.sh root@<host> [root@<host>…]   # build here, install there, restart
ssh root@<host> 'journalctl -u wabot-deploy -f'
ssh root@<host> wabot-deploy doctor
```

**One static musl binary, built here, for every node.** `cross.sh` uses
`zig cc` through `cargo-zigbuild`; the prerequisites are
`brew install zig protobuf` and `cargo install cargo-zigbuild`.

This replaced building **on** the node, which was the rule here for a
long time and for a good reason — it removed the whole class of "the
binary does not run there". Three things ended it, and the third is the
one that cannot be worked around:

- **It stopped fitting.** `rustc` on the final crate was OOM-killed on
  the one-core box (2026-08-12), and had taken `clippy-driver` three
  days earlier. It builds again with `CARGO_PROFILE_NODE_LTO=false` and
  sixteen codegen units, which is the profile degraded to fit.
- **It takes the machine away.** sshd cannot fork while the build holds
  the memory, so for three or four minutes the node answers HTTPS and
  refuses logins — and once, for two and a half hours. Use the console
  over HTTPS to tell "busy" from "gone"; retrying SSH only adds load.
- **One binary cannot serve both nodes.** Ubuntu is glibc, Alpine is
  musl. Building on each is two artifacts, and the Alpine box could not
  build this one at all — 972 MB of RAM, and it filled all 512 MB of its
  swap on the final crate.

Cross-building is ~2 minutes on eight cores with the profile *intact*,
and both test nodes now run the identical artifact — verified by sha256
on each. `deploy.sh` is still there for building on a node when that is
what you want; it now knows `apk` as well as `apt` and `dnf`.

Two things it does not do: it does not touch the systemd unit, and it
keeps the binary it replaced at `/usr/local/bin/wabot-deploy.previous`,
which is the way back if the new one does not start.

**And check `/tmp` before believing a node is out of memory.** It is
tmpfs. A forgotten source tree with its `target/` sat there for three
days holding 702 MB — 37 % of the machine — and that, not the size of
the binary, is what had made building impossible.

## Releasing

```sh
# bump version in Cargo.toml, commit, then:
git tag -a vX.Y.Z -m "…" && git push origin main vX.Y.Z
```

The tag is the trigger and the tag is the version; the workflow refuses
to build if `Cargo.toml` disagrees. It produces one static musl binary
plus its checksum, which is what the console's updater downloads.

Publishing a release is outward-facing. Ask first.

## The network and the databases

A separate subject, with its own documents and its own decisions:

- [`docs/network.md`](docs/network.md) — the plan and the record for
  enrolment, the overlay, errands, capabilities, edges, the census and
  node management. **Read its "What it is for" before the phases.**
- [`docs/databases.md`](docs/databases.md) — managed PostgreSQL, MySQL
  and Valkey on top of `service` and `replica`.
- [`docs/naming.md`](docs/naming.md) — how a name is derived and which
  authority can sign it.
- [`docs/allowlists.md`](docs/allowlists.md) — who may connect through
  each door: the node's console and registry, an organisation's console, a
  project's registry, every service's names and published ports, and SSH.
  What is always let in, how a list travels with a name to the nodes
  serving it, the kernel's chain, and the way back from a list that shut
  its author out.
- [`docs/egress.md`](docs/egress.md) — where a project's containers may
  connect past its own network and which nodes they leave through: a list
  per project, enforced at the bridge on every node running a copy, and
  carried to them in the directory.
- [`docs/dns.md`](docs/dns.md) — the nodes as authoritative name
  servers: the `dns` capability (off until turned on), zones and records
  as a project's resource, which nodes answer for each zone, and the names
  each node answers as.
- [`docs/connections.md`](docs/connections.md) — a service holding a
  database or a bucket of its own project: a user or a key made for it
  alone, a database's users with less than its administrator, and
  variables that are references the node resolves at every deployment.
- [`docs/mcp.md`](docs/mcp.md) — agents over the Model Context Protocol:
  what a project or the node lets one hold, connecting one, what a person
  grants and until when, the tools at each console, what stays in the
  console and in no tool, and why no value of a variable is ever in an
  answer.

Four things belong here because they change what you may do, not what
happened:

- **A node's id is its own**, minted at `install` and kept for ever.
  The enrolling node allocates the overlay address and nothing else.
- **A node that joined before v0.4.0 must re-join.** The direction
  inverted and a hash cannot be presented.
- **The first hop of an update is manual**, with `cross.sh`: a node too
  old to understand the instruction refuses it with a sentence about
  versions, and that is exactly the node somebody wants to update.
- **A service is administered from the node where it was created.** What
  lands on a receiving node is derived: not editable there, evictable
  there. A **replica** is the unit, not a service.

## Things that are still open

- Agents over MCP (`docs/mcp.md`) shipped in the v0.51.1 beta; v0.51.0
  could not connect one from a browser. **What was built since shipped
  in the v0.52.0 beta** (built 2026-12-21 and 22): a project's DNS; **the node itself as
  something an agent can be granted** (`docs/mcp.md`, "The node is a scope
  too", migration 0091), with thirty-three tools at the node's console and
  none at an organisation's; and the rest of a project, thirty-four more
  at every console — a service whole, shared variables, databases, stores
  and buckets, and what is an owner's. **Who may connect is an agent's
  since 2026-12-25** (decided by Jorge, six tools, each asking first when
  it changes whom something lets in): a service's list, a database's, a
  project's shared lists and its registry's. And the nodes a project
  leaves through are an owner's agent's, asking first
  (`set_project_exits`, asked for by Jorge the same day). **A value
  nobody has yet is made by the node** (asked for by Jorge on
  2026-12-31): `generate` on the three tools that write variables, from
  a list of methods — random values and Ed25519 and EC private keys, a
  key as its PEM on one line, in base64 or with `\n` where each line
  ends — and the value is in no answer.
  No RSA: ring makes none. **A service is given a database or a bucket
  of its project without anybody holding what opens it**
  (`docs/connections.md`, asked for by Jorge the same day):
  `connect_service` and `disconnect_service`, both asking first. **A
  client that can open a page is sent to the approval of what it asked**
  (`docs/mcp.md`, "The client opens the page", asked for by Jorge on
  2027-01-01) and the call waits for the answer, which is still a
  passkey's on the console's own page; it needs `wabot-feature-mcp`
  0.2.2. **These three shipped in the v0.53.0 beta.** Sixty-two
  tools at an organisation's console and ninety-five at the node's. The
  destinations a project may connect to are in no tool, and neither is
  anything that makes a way in. Each part was walked on the two VMs; `deploy_release`
  and a name answered by two nodes were not.
  Walked between the two VMs with `scripts/vm_agents.py` (2026-12-18)
  and with Claude Code 2.1.347 as the client (2026-12-19): connecting,
  queries, control, the question before a stop and the token's renewal.
  **Not seen: the dialog Claude Code draws for that question, claude.ai
  — which needs a real node — and any page by anybody's eyes.** Claude
  Code names itself by a URL at `claude.ai` that the node fetches, so a
  node with no way out cannot be connected to by it. The door is off on
  every node until its operator turns it on, and every project is closed
  to agents until an owner opens it.
- **Connections** (`docs/connections.md`, built 2026-12-31, shipped in
  the v0.53.0 beta): a service holds a database or a bucket of its project by a
  user or a key the node makes for it alone, and its variables are
  references resolved at every deployment. A managed PostgreSQL has
  users with less than its administrator — `read`, `write`, `all` —
  written into the running server by the node holding its primary, on
  its instruction, restarting nothing. Migration 0092. Walked on the VM
  with PostgreSQL 17 and a Garage store. **Not built: users for MySQL
  and Valkey** — MySQL needs a command run inside a running container,
  which the runtime cannot do yet, and Valkey a restart for the first
  one. Not run: a primary on another node. `errand::USERS_SINCE` is
  0.53.0, the version it shipped in. Three things for
  whoever touches it: a connection string is spelled in one place
  (`Database::url_as`); a lesser user's tables are handed to the
  administrator at every writing, because an owner writes its own table
  whatever else it holds; and `users: None` on an instruction touches
  nothing where an empty list drops them all.
- Passkeys, trusted devices, approval from one, links and Activity
  (`docs/access.md`) shipped in v0.47.2, the first release since v0.45.0
  that is not a beta, after the v0.46 and v0.47 betas ran on real nodes.
  Never walked on the VM with its CA trusted, nor browser by browser:
  the QR on "Add a device" and the island's error line are unseen.
- Reconcile checks whether a container runs, not whether its port
  mappings match the rows.
- Images are collected per service, by number (`infra::deploy::surplus`,
  two by default, on Node › Resources): the one running and the newest
  always stay, and the rest go with their releases and their registry
  tags. Not collected: a repository no service points at any more — what
  an image field that changed repositories leaves — nor a managed
  engine's; `wabot-deploy clean` shows them. A push holds its bytes under
  its lease for a day, so a collected image gives its disk back once that
  lease has run out: a pass every hour has containerd collect, by deleting
  an empty lease with `sync`, because containerd has no call for it.
  A push never unpacks — the deploy does — and the same pass gives back the
  unpacked tree of every image nothing here uses, keeping its blobs for the
  copies elsewhere that pull them (`docs/architecture.md` §10.23).
- A repository no plain container runs from keeps its trees: a record there
  sharing a config with a service's image protects it, which is what an
  orphan left by the registry changing host did on the VM (`localhost/…`
  once the node had a domain). The rule should be "a tree only for what is
  used here, whatever the repository", with "used here" counting releases'
  references as `clean`'s `wanted` does, because a push to
  `<project>/<service>` need not match the image field. The orphan's
  records and blobs stay for ever too; either collection recognises the
  node's old registry names as the same repository, or Node › Resources
  lists the repositories no service names, with their size and a button.
- `images::unpack` logs `unpacked` even when every layer was already
  there, so each Postgres's `ask` container writes one a minute. It should
  log only when it applied a layer, and how many.
- The updater does not rewrite the service file, neither the systemd unit
  nor the OpenRC script; a release that changes either has to say so in
  its notes. `install` rewrites it, and restarts a node whose process
  runs with fewer open files than the file grants.
- No rollback button for an update — rolling back a migration is not a
  file operation, which is what the database copy is for.
- A wildcard certificate from Let's Encrypt (DNS-01, ordered by the node
  holding the project's zone and sent with its key to the edges) has not
  run against a real authority, nor between two nodes. `docs/dns.md`,
  phase 7.
- `scripts/deploy.sh` prints `line 76: release: command not found` on
  every run. Harmless, and it is exactly where somebody looks when
  something is wrong.
- Health and failover across the upstreams of one name. Today a dead
  replica keeps its share of the traffic until the owner notices.
- A tunnel that dies comes back (`docs/network.md`, phase 13, built
  2026-11-23): `infra::network::repair` converges every thirty seconds,
  redials a dead tunnel's next address, moves a node behind NAT to a new
  port after three minutes while its authority still answers over HTTPS,
  and the side that waits forgets a learned endpoint three minutes after
  it went stale. **A pass leaves alone the endpoint of a peer it has
  heard from within the last one** (2026-12-25): node-0 wrote a name's
  address — a private one — over the address the kernel had learned,
  every thirty seconds, and its edge answered 502 for copies that were
  up. A peer that moves is followed thirty to sixty seconds after it goes
  quiet. The port travels with the report and the census
  (`node.listen_port`), and a node moves only when every sibling on its
  LAN has said its own. Run between the two VMs; not yet met on node-l1.
  The forgetting, which is also the only cure for a dialler whose clock
  went back, has run only in a test: the two VMs are one network, and on
  its own network the waiting side judges nothing by age.
- One instruction per node (`docs/network.md`, phases 14 to 16) is built
  for plain services, databases, stores and names, and has run between
  the two VMs — a store has not — and not on node-0 and node-l1. Left of
  it: stopping what an instruction does not name by asking containerd
  (the placement form still stops a copy before it moves its row), a
  store's buckets and keys on its owner, which still go from a form into
  Garage, and the small ones the plan lists last: a test each for `Zone`
  and `Directory`, and one place for `Manage`'s and `Command`'s
  questions. `errand::LOG_SETTINGS_SINCE` is 0.50.0 for the reason
  `DIRECTORY_SINCE` was: it has to be the version this ships in, and a
  database's ceilings and log settings ship with it.
- A node learns what the node it joined runs from that node's answer to a
  report (`api::Heard::version`). Before, it never knew, and took it for
  too old to read a list: a private node's name with a list was withdrawn
  from the public node answering for it. An authority older than this
  still says nothing, so the name comes back when that node is updated.
- Projects are kept apart by the kernel (`infra::isolation`, two chains
  from `FORWARD` and `INPUT`), verified on the VM on 2026-11-19, and its
  overlay half between the two VMs on 2026-11-20: a container reaches no
  node's overlay address, and an edge reaches a copy on another node. A
  remote standby streaming has not been seen — `docs/vm-walk.md` §2.0.
- A container is let through a machine that refuses by default
  (`infra::passage`, `docs/architecture.md` §10.26, 2026-12-25, shipped
  in the v0.52.2 beta): two
  chains at the end of `FORWARD` and of `INPUT`, each asking the ones
  that keep projects apart first, and `ip_forward` turned on again every
  ten seconds. Until then the node only dropped there, and beside Docker
  or ufw a container reached its gateway and nothing past it. Walked on
  the two VMs with the policy at `DROP`, with Docker, with ufw and after
  a restart. Not run: firewalld, which `doctor` names and nothing here
  opens; a machine with rules in both of iptables' backends; a standby
  following its primary on another node. Not confirmed on the node that
  reported it. Under ufw, what the internet reaches — the web ports, the
  tunnel's, a published database whose primary runs elsewhere — is still
  the operator's to open, and ufw's log names as blocked what the node
  lets in after it.
- A name whose copies all run on other nodes resolves to a stand-in in
  `10.42.255.0/24`, and the node carries the connection to the door of a
  node running one (`infra::reach`, `docs/network.md` "A project's names
  reach the nodes it runs on"). TCP only. A copy here always wins, and
  nothing fails over to one elsewhere. A node before
  `errand::DIRECTORY_SINCE` (0.44.0) has no door, and **that constant has
  to be the version this ships in**: the working tree says 0.44.0 for that
  reason.
- Where a project may connect (`docs/egress.md`) is enforced by address
  and by name on every node running a copy, verified between the two VMs
  on 2026-11-20. A closed project's DNS is answered by the node
  (`infra::egress`), and a name off its list is never asked upstream.
  The nodes it leaves through are its exits: TCP only, carried through
  the door to a node that turned `exit` on and granted it, verified
  between the two VMs on the same day. When no exit answers, nothing
  leaves, and the reason reaches only the log. Rotation across two exits
  has run only in a test, because it needs a third node. An exit that
  held no copy keeps the project's empty row after it is no longer
  chosen. `errand::EGRESS_SINCE` is 0.44.0 for the reason
  `DIRECTORY_SINCE` is.
- The isolation chains are healed when a jump is missing, not when a
  chain was emptied with its jump left in place.
- A copy on another node keeps the service's volumes on that node's disk:
  `errand::Host` carries them, and a node older than
  `errand::VOLUMES_SINCE` (0.48.0, the version this ships in) is refused a
  copy that keeps one. Such a copy is never moved, by the form or by a
  drain, because nothing carries its data to another node; its backup is
  that node's own. Deleting the service leaves the far copy's directory
  there as an orphan `doctor` reports; on its own node a deletion takes
  every directory named for it, the ones of copies it no longer has
  included (`volumes::kept_for`). Not yet run between two machines.
- Disk is not enforced — a container's writable layer and its volumes
  can fill the machine's filesystem.
- A service made before every one was born with a ceiling keeps no CPU
  ceiling until its resources form is saved, and a copy placed here by a
  node older than 0.42.0 can still arrive with no memory ceiling.
- A running container no row claims — what a restore from an older
  backup leaves — is on no page.
- A database that is not running is in a backup as its files lie, and a
  restore into a copy starts from either shape (`docs/databases.md`, "A
  database that was stopped was in no backup"): until 2026-12-23 it was
  said to run elsewhere and left out. Walked on the VM with the three
  engines. Not run: `restore-node` itself, a copy at rest through a
  bucket or SSH, and a start while the files are being copied.
- **`restore-node` brings a database back empty** when it was running at
  its backup and the machine no longer holds its volume: the tool's files
  land beside an empty data directory, nothing unpacks them, and the
  engine initialises. Seen on the VM by placing a backup's tarballs where
  `restore_volumes` leaves them; not fixed. One copied at rest comes back
  as it was.
- A service's Stability tab (`docs/stability.md`) judges availability,
  memory, CPU, traffic, disk, backups and replicas from ten-minute rows
  every node writes for the copies it runs, and events written where they
  happen. Crash, OOM kill, stop, start and deploy ran on the VM, and a far
  copy's history between the two VMs on 2026-11-21. Not yet: the edge's
  5xx per service and a standby's lag in seconds; a copy removed from a
  service takes its history off the page. `errand::HISTORY_SINCE` is
  0.45.0 for the reason `DIRECTORY_SINCE` was.
- A store of buckets is one copy, on the node chosen when it was made —
  "Runs on" is written and has not run between two machines. Each bucket
  is `<bucket>.<domain>`, with an HTTP-01 certificate of its own; the
  domain cannot change once the store exists, and a bucket made on
  0.38.0 has no name, only its path. Its backup
  has Garage's ten-minute window between the metadata
  snapshot and the last block copied. It restores into a copy beside it,
  without its keys. aws-cli, boto3, the JavaScript SDK and rclone ran
  against one through the edge; a real browser and ACME have not —
  `docs/buckets.md`, "Where it stands".
- MySQL is one copy: no read-only copies, and a restore reaches the
  moment of a backup. The grants the replica phase needs are already on
  every one — `docs/databases.md`, "MySQL".
- Valkey is one copy too. Its "Runs on" ran between node-0 and node-l1,
  but a backup taken there and a client reaching it by name have not
  been seen. A store's container gets `memory.high` 16 MB under its
  ceiling, without which dirty AOF pages got it killed at 64 and 128 MB —
  `docs/databases.md`, "Valkey".
- A database whose primary was made on another node is reached by name
  from every node of the project. Its backups and restores are that
  node's. Nothing moves a primary once it exists. Its name, published port
  and certificate are the owner's, as at home: the port is forwarded from
  the owner over the overlay. Creating it, its certificate and reaching it
  by name ran between the two VMs on 2026-11-20. A standby on a third node
  and the forwarded port have not — `docs/databases.md`, "A primary on
  another node".

All four, and the rest of what the VM walk of 2026-10-14 left, with how
to reproduce each and how to re-test what it fixed:
[`docs/vm-walk.md`](docs/vm-walk.md).

**A copy is started from its instruction, on every node.** Asked for by
Jorge on 2026-11-18 and built on 2026-12-09. A copy here was built from
the owner's rows and a copy elsewhere from the rows an errand wrote, so
whatever the errand did not carry worked on one node and silently not on
the other: ceilings, the release, the ports, the volumes and the log's
timestamps each went that way, and a database's CPU ceiling after them.
Now one builder makes the instruction for each kind — `Deployer::said`,
`standbys::said_here`, `stores::said_here` — the owner starts its own
copies from it (`instruction::Said`), and another node starts from the
one it was sent and kept (`service.held`). Three things follow for
whoever adds a setting:

- **A field added to `Service`, to a database's row or to a store's does
  not compile** until `instruction::instructed`, `managed`, `engine` or
  `store` says whether it is who the thing is or something a copy is
  started with, and the second has to be on the instruction to be said.
- **A container carries what it was started from** (`wabot.instruction`),
  and a deployment leaves one that already matches. So an instruction may
  be said twice, a boot restarts nothing, and "start it again" is
  something the instruction says (`afresh_since`, the Deploy button). A
  field that starts no container goes in the list for its kind in
  `instruction`, or changing it restarts every copy. A database's slots
  are not in its list: a standby added beside a primary restarts it.
- **A release that adds a field restarts the copies whose instruction
  sets it**, once, at its first start, because the digest is of the
  instruction as that version reads it. That is the point — a node that
  was too old to read a field takes it up — and its notes have to say so.

`Deployer::placed` is the one call for a change of placement,
`Deployer::room_on` the one question about a machine's room, and
`publish::targets` the one answer to where a published port goes.

**A name is routed from its instruction, on every node.** The same rule,
built the same day: `names::said` builds what every node chosen for a
name is told, this one included, and `names::answer` is the one reading
of it. A route of this node's own carries its list as one made for
another node does, so whatever is added to a name has to be on
`errand::Edge` to work here at all. `docs/network.md`, phases 14 to 16.

**A copy that stops on its own is started again, and a deployment that
failed is not.** Decided by Jorge on 2026-10-17: restart with a growing
wait — at once, then 10 s, 30 s and up to five minutes, forgiven after ten
minutes up — and never what an operator stopped. `Deployer::watch` runs
every ten seconds and tells the two apart by the address: a failed
deployment clears it, so a copy with an address and no container is one
that died. It is also what brings back a copy the boot's `reconcile`
skipped because containerd was not answering yet, which on the VM node was
every one of them. The reason lands on the copy's row: when, how it
stopped, and its last line.

**Services are held apart from the node by the kernel.** Decided by
Jorge on 2026-11-18: memory is never promised beyond what the node may
allocate, and CPU may be. Every container is created under one parent —
`wabot.slice` on systemd, `/sys/fs/cgroup/wabot` elsewhere — whose
`memory.max` is the machine less the memory reserve, swap 0, and whose
`cpu.max` is the cores less the CPU reserve, at weight 10 against the
node's 100. `serve` writes it at every start and the reserves form
rewrites it live. Each container also gets `pids.max` 1024,
`memory.oom.group` and `oom_score_adj` 500; the node lowers its own to
-900. Measured on node-0 before: every container at -998, inherited from
containerd's unit, and the node at 0 — a shortage killed the console
first. A machine refuses a promise on memory only; an organisation's CPU
quota still refuses. The parent is fixed when a container is created, so
**the first start of a version with the guard recreates every container
once** — a release carrying it has to say so in its notes.
`docs/architecture.md` §10.17.

**Every service is born with a ceiling, and no form takes one away.**
Phase 2 of the above, asked for by Jorge on 2026-11-18. The form that
makes a service shows 128 MB and ½ core and needs both — fixed, never
sized to the node, because Jorge found 256 MB too much; a POST that never
saw the form gets the same, an emptied field is refused. Databases and
stores are born with their size and ½ core. Creating is a promise like any
other: refused when the memory does not fit the node the first copy goes
on, or the organisation's quota. **Whatever makes a service asks
`Deployer::room_to_make`** — until 2026-12-22 only the form for a plain
one asked, and a database, a store and a copy restored beside either were
made past a full node (`docs/architecture.md` §10.24). A service from before that has no memory
ceiling is given one at boot, before `reconcile`, from what its copies
used — the smallest rung at or over half again their `memory.peak`, never
under 128 MB — written into the running container's own cgroup without a
restart (`deploy::ceilings`). A copy on another node is measured by what
that node reported and takes it with a deployment there. Their CPU is left
alone: half a core would cripple a service that has been using eight, and
the node's whole share is the same as none. What is already running is
not refused, so a node can find itself promised past what it has; its page
says so and it refuses the next promise of memory. node-0 will: 1.87 GB,
four services with no ceiling.
`docs/architecture.md` §10.18.

**A stopped service holds nothing, and starting it is a promise.**
Decided by Jorge on 2026-11-18: stopping takes a service's copies to
none, so neither the node nor the organisation counts its memory or CPU
(`Service::promises`), and its disk still counts because its volumes are
still there. Starting it again is admitted inside `Deployer::deploy`,
before any branch that sets it running: the quota and every node holding
a copy, the reason on the row and the service left stopped. A ceiling is
asked of the nodes running the copies, never of the owner, and a promise
that does not grow is never refused. `Room.held` is what the service's
copies add to that node's sum, by the walk that makes the sum. 0.42.0
had it per copy: lowering a ceiling on an over-promised node was refused,
and placing a copy admitted one ceiling more than there was.
`docs/architecture.md` §10.19.

**Timestamped logs are a switch, and the switch shows its price.**
`file://` is the default: containerd appends the container's bytes and no
process sits between them, which is why it cannot stamp a line or say
which stream it came from. `binary:///path` hands the streams to a
program instead — `wabot-deploy log-writer`, one process per copy. The
protocol is measured and written down in `cli::log_writer`, including
the part that is a trap: fd 3 is stdout, fd 4 is stderr, and **fd 5 is a
readiness pipe containerd blocks on until it closes** — a logger that
reads only 3 and 4 hangs container creation for ever, with no error
anywhere.

Off by default per service, because it reintroduces the hazard that chose
`file://` in the first place: a pipe nobody drains fills up and blocks
the container's next write. So the writer has **no `?` in its loop** — a
failure drains and discards, because losing lines is bad and hanging a
service is worse.

**A cost stated on a form has to be one the machine agrees with.** The
first version of this said "under 1 MB per copy", which is true of
private memory (0.32 MB measured) and would have been called a liar by
`top`, where each logger reads 8.1 MB — almost all of it this binary's
own text, shared with every other `wabot-deploy` process including the
node. Both numbers are on the form now. So is the disk one: the prefix
is 28 bytes against a mean line of 148 measured here, so the same
retention budget holds about a sixth fewer lines. **Timestamps are paid
for in history**, and that is the sentence somebody needs before they
turn it on, not after they go looking for a log that is no longer there.

**Nothing asks a certificate authority for a name that does not point
here.** The check existed — `dns::resolves_here`, with four answers and a
sentence for each — and it was asked in one place: the form where a
hostname is typed. A hostname is typed once; the renewal loop runs for as
long as the node does. So a domain that expired, or a record somebody
repointed, was two failed validations a day against an authority that
locks the account at five an hour — and the lock is per account, so one
moved name takes every other name on the node with it. `acme::ensure`
asks before it spends anything, after the freshness check so a certificate
that needs nothing costs no lookup.

**An empty allowlist lets nobody in.** Decided by Jorge on 2026-11-14:
"everyone" is the two lines `0.0.0.0/0` and `::/0`, written down by
somebody, and a service or database is born with the list its form was
given. So a service a test makes through the repository, or through a form
with no `allowlist`, is closed — and `tell_edges` withholds a closed name
from an edge whose version is older than `errand::ALLOWLISTS_SINCE` or
unknown, which is every test node that does not set one. A test about
something else opens its service; it does not lean on the default.

**The firewall writes nothing unless it is armed.** SSH and published
ports are guarded by iptables rules in a chain of their own
(`infra::firewall`), and only `serve` and `wabot-deploy allowlist` arm it.
The rules that keep projects apart (`infra::isolation`) ask the same
switch.
That is what lets the suite run as root inside the VM without rewriting
the node's firewall. A test that needs the rules tests `render`, never
`converge`.
