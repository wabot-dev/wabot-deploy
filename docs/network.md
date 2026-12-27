# A network of nodes

Public nodes are entry points; private nodes run containers. Any public
node can be an edge for a name whose container lives on a private one,
and a name can eventually be served by a group of them.

## What it is for

**A service is administered from the node where it was created**, and
never by going to the machine it happens to run on. That node is where
somebody says how many replicas it has and where each of them goes —
here, or on a node that joined. Staying local is a placement like any
other.

What lands on the receiving node is **derived**, and reads that way: the
project and the replica are not editable there, because the instruction
came from somewhere else. The one thing that node's operator can always
do is **evict** it — a danger zone that says where it came from and
removes it. Not modify: modifying would be two nodes disagreeing about
one service with no way to settle it.

That is the same rule the grant already follows in the other direction.
The machine is yours even when the orders are not, and joining is not a
loss of control.

**The owner also decides who serves it.** A service's edges are chosen
from the same page, and they can be *any* public node on the network —
not only the one the service lives on. So the owning node configures two
things about a service: where its replicas run, and which public nodes
answer for its name.

That is what the `claim` table from phase 0 was written for. Any node
can ask any public node to serve a name, so the second claim on one
hostname is refused and names who holds it — a machine cannot resolve
two authorities pointing one name at different backends, and choosing
silently would make the wrong one look right.

Three consequences that shape everything below:

- **A replica is the unit**, not a service. A service has a number of
  them and each names its node, repeats allowed — two on one machine is
  a thing somebody will want. So a container id has to carry the replica
  index rather than being derived from the service, which reaches the
  runtime, the reconciliation on boot, and routing.
- **State has to travel back.** A page that administers a replica it
  cannot see the state of is a page that is lying. The poll a node
  already makes is where that goes.
- **An edge reaches a replica through its node, not at its container.**
  A container's bridge address is `10.42.<project>.<n>`, which is not
  unique across nodes — two nodes each numbering a project 2 is normal
  and has to stay normal. And the overlay is a `/24` of *node*
  addresses on purpose. So a replica that something elsewhere has to
  reach needs a port published on its node's overlay address, and the
  edge proxies to `10.42.0.<node>:<port>`. `proxy.rs` still needs no
  changes — it already proxies to an arbitrary address — which was the
  whole reason for choosing an overlay in the first place.

  It also keeps the edge dumb: the owner knows where its replicas are
  and whether they are up, so the errand carries the upstreams. An edge
  that had to discover them would be a second thing with an opinion
  about where a service is.

This document is the plan and the record of what was decided and why.
Phases 0 to 7 are in the tree and verified between two real nodes.

**What 5 and 6 left open is closed.** A replica placed on another node
and then brought home used to leave its container running there with
nothing naming it — the page that placed it had no way to say stop. Both
errand kinds now carry the *whole* of what a node should be running: a
`host` errand names every slot that node holds, and an `edge` errand
every upstream for that name. **An empty list is a real instruction**,
not a reason to skip sending one, which is how a node finds out that its
last replica went home or that it no longer serves a name.

## The shape

**Authority is directed. There is no agreement to reach.**

The obvious design for "several nodes share a configuration" is
consensus, and it is an order of magnitude more machinery than this
product should carry. It is also the wrong question. A node does not
need to agree with its peers about the world — it needs to know **which
of them it takes instructions from**.

So a node *grants authority* to another, and the holder sends *errands*:
"host this container", "be the edge for this name". Two nodes that
granted each other nothing cannot affect each other, and nothing has to
be reconciled because nothing is shared.

Three consequences worth stating, because they are what makes this
cheap:

- **Joining is not a loss of control.** It is one row, written
  deliberately, and revocable from the node that wrote it.
- **The shared-configuration phase mostly disappears.** It becomes
  "instructions and their acknowledgement" rather than replicated state.
- **Certificates mostly take care of themselves.** An edge is public, so
  it can answer ACME for the names it serves. Sharing only becomes
  necessary when two edges serve one name and DNS spreads the challenge
  between them — a deferred problem, not a blocking one.

**Public and private is about reachability, not policy.** A public node
has an address the internet can dial. That is the entire difference, and
it is why `Kind` is derived from having an endpoint rather than trusted
from a setting somebody can set wrongly. An unrecognised kind reads as
private: a node we cannot place must never be offered as somewhere to
send the internet.

**A name belongs to one authority.** A second claim is refused rather
than merged or overwritten, and the refusal names who holds it. Two
authorities pointing one hostname at different backends is not a
conflict a machine can resolve, and choosing silently would make the
wrong backend look like the right one. Claiming a name you already hold
succeeds — an errand sent twice must not fail the second time.

## The overlay

WireGuard, not a reverse tunnel. The deciding reason is that `proxy.rs`
needs **no changes**: it already proxies to an arbitrary address, and
across an overlay a private node is simply `10.x.y.z:port`.

It works behind NAT because the private node opens the UDP session
outbound and `PersistentKeepalive` holds the translation open, so the
public node can send packets back without ever having dialled. The
condition is that the public node has a stable address — which is what
makes it public.

**Kernel, and the spike is why.** This section used to argue for
`boringtun`: kernel WireGuard is faster, but a one-core node running TLS
and HTTP runs out of CPU somewhere else first, and requiring a kernel
module reopens the class of failure Alpine keeps surfacing — no
iptables, no cgroups mounted, no overlay module. A userspace crate keeps
the one-binary promise.

The spike, run on both nodes, said the premise was wrong:

- The `wireguard` module is **in both kernels** (Ubuntu 26.04 / 7.0,
  Alpine 3.23 / 6.18), and `ip link add type wireguard` creates the
  interface with **no `wireguard-tools` installed**.
- On Alpine, **`/dev/net/tun` does not exist** — it appears only after
  `modprobe tun`. Userspace WireGuard needs it.

So userspace does not avoid a kernel module. It swaps `wireguard` for
`tun`, adds a device node that is not there, and carries the whole data
path in this process. Every argument for it was an argument against a
cost the kernel path turned out not to have.

`wg-quick` was never on the table anyway: it is a bash script, and
Alpine has no bash.

**Netlink from inside the binary, not `wireguard-tools`.** Neither node
had `wg` installed, and installing it would put a package manager in the
path of joining — on Alpine especially. `defguard_wireguard_rs` speaks
the kernel's generic-netlink API directly: no C, no packages, and its
`Key` is the same Curve25519 key `network::keys` stores, so the binary
carries one copy of curve25519 instead of the two a separate x25519
dependency cost.

## Enrolment

From a public node: "add private node" mints a token. The token carries
the public node's id and name, the endpoint its control plane answers
on, its overlay public key, its own overlay address, the address it
allocated for the joiner, and a bearer secret.

Spending it has **two doors and one implementation**. `wabot-deploy join
<token>` is the sibling of `install`, for a machine somebody is already
logged into; the joining node's own console has a form, for the far more
common case of a node that is already installed and already answering,
where sending somebody to find its terminal would be sending them away
from where they are. The order of the writes below is a safety property
rather than a detail of how it was typed, so it lives in
`network::join` and both doors are thin.

The pattern already existed twice — `setup-token` and people invitations
are both "a single-use secret, shown once" — and the push-token fix from
the same work was the template for showing it without putting it in a
URL. That is what this uses: the redirect carries a nonce, the page
spends it, and what is stored is the hash.

Written, and these are the decisions inside it.

**The token is one opaque blob, versioned.** `wdj1.` then unpadded
url-safe base64 of the fields. Six flags would be four chances to
transcribe something wrong, and three of the four failures do not
surface until a tunnel does not come up. The prefix means a paste is
recognisably a join token, and a later field can be added without an
older node reading a newer token as a corrupt one. Single use, 24 hours,
shown once, hashed at rest.

**The joining node brings its own identity; the authority allocates only
an address.** Tempting to allocate the id here too — the address is
allocated here — and wrong: a node that joins two authorities would be
two nodes with two identities, and "which node ran this" would have two
answers. So the id is minted at `install` and travels in the callback.
The cost is that a claimed id could collide with one already known, so a
collision is *refused* rather than merged; the upsert underneath would
otherwise let a joining node overwrite the row it collided with,
including the authority's own.

**The callback is the one exchange that runs the other way.** Every
other message travels from the authority to the node that granted it.
This one has to go back, because after `join` has written the grant the
authority still does not know the node exists. Ordinary HTTPS on the
control plane — the same hostname and certificate the console is on, no
new listener, nothing to do with the overlay.

**`join` calls before it grants.** Both orders leave something to tidy
up when the exchange half-fails. This one's leftovers are harmless: an
authority that knows about a node not yet obeying it can be re-joined,
whereas a node obeying an authority it never reached would have granted
power over itself on the strength of a pasted string. Both halves are
convergent, so the fix either way is to run it again with the same
token — spending is idempotent *for the node that spent it*, which is
what makes a lost response survivable.

**The authority is trusted by a public root or by the CA its token
pins** — never by nothing, which would hand the bearer token to whoever
answered. It needed a public certificate until 2026-11-20; what replaced
that is below, under "A self-signed authority".

**Overlay addresses are `10.42.0.0/24`, lowest free first.** That is
the one `/24` project bridges deliberately leave alone; the rest of
`10.42.0.0/16` has always been theirs, one `/24` per project.

It was written as a `/16`, under a comment explaining why that range sat
safely away from what a VPS or Docker would use — checked against the
outside world and not against this product's own container networking.
It worked by two accidents: project indexes start at 1, so the overlay's
first 254 addresses landed in the reserved slot, and a bridge's `/24`
outranks a `/16` in the routing table. The `/16` would have claimed a
route over every project bridge on the machine and handed out
`10.42.1.x` — inside project 1's subnet — at the 255th node.

A `/24` is also the honest description: **an overlay address names a
node, never a container.** Reaching a container on another node goes
*through* that node, which is what lets two nodes each have a project
numbered 2. Nothing in flight had to move — every address already
allocated was inside the `/24`.

Lowest free rather than next, so an overlay whose nodes come and go
stays dense enough to read. A pending token holds its address — it is
already written into something somebody is carrying — and a node that
**re-joins keeps the address it already has**: moving it would mean
reconfiguring both ends of a working tunnel, and a spent enrolment holds
its address for ever, so the old one was never given back.

**Keys exist before there is a tunnel.** Curve25519, generated on demand
the first time a node enrols or joins, private half in `setting`, public
half in the node row. Not a phase 2 decision in disguise: the kernel
module and `boringtun` read the same base64, so this commits to nothing.
It is here because the key travels *in the token*, and a field added to
the token later means every node that already joined has to join again.

### A self-signed authority, by pinning its CA — built 2026-11-20

What it is for: two nodes with no public certificate — the two VMs
`scripts/vm.sh` makes — joining each other, so "Runs on" and everything
between two machines can be walked without node-0 and node-l1. Three
calls trusted public roots only, and each now trusts one thing more:

1. **The token carries `ca_sha256`**, the SHA-256 of the authority's
   local CA — made once at install, in `local_ca`, never rotated. An
   optional field, so no `wdj2.`: an older joiner ignores it and is
   refused as before.
2. **The join verifies against it before sending the bearer.** The node
   serves its leaf with the CA in the chain
   (`the_chain_includes_the_authority`); `call::Authority` tries the
   public roots, then accepts the handshake only if a certificate in the
   chain hashes to the pin, and verifies the leaf against that CA as
   against any root — name, dates, signature. **The CA, not the leaf**:
   the leaf is reissued whenever a name is added, dozens of times a day
   on the VM, so a leaf pin would break between minting a token and
   spending it. The answer hands the CA over; one that is not the pinned
   CA is refused before anything is granted (`NotItsAuthority`), because
   it is what every later call trusts.
3. **Every poll after the join trusts the public roots and that
   authority's CA** — `Trust::anchor`, the `ca_pem` kept on the
   authority's row — for that authority's endpoint alone.
4. **And a copy placed here pulls from that authority's registry
   trusting the same CA.** Found on the way: the copy reached
   `wabot-dev-2`, and containerd refused the pull as an unknown issuer.
   Its transfer API takes no CA, only a `hosts_dir`, so the errand that
   brings a registry's credential writes the authority's CA to
   `<data>/registries/<host>/ca.crt` and every pull points containerd
   there. containerd adds what it finds to the machine's roots rather
   than replacing them, and a host with no entry pulls as before — both
   measured with `ctr --hosts-dir` before any of it was written.

It weakens nothing: the pin travels with the secret, and whoever could
alter the token could already take the secret. A CA regenerated by a
fresh install means its nodes join again, as a new key would. The other
shape — the whole CA in the token, no verifier of our own — costs ~600
more characters in every paste.

**What the VMs said.** `wabot-dev`'s domain set to
`lima-wabot-dev.internal`, which Lima's DNS answers inside both VMs;
TCP 443 open both ways on `user-v2`. A token minted on `wabot-dev`, spent
from `wabot-dev-2`'s console: joined, WireGuard handshaking at once over
UDP 51820, the channel verified both ways in 2–3 ms. `pushes/whoami` given
a second copy on `wabot-dev-2` ran there from `wabot-dev`'s registry, and
`wabot-dev`'s edge served its name from both copies. The tests are a
loopback TLS server signed by a node's own CA: the right pin, the pin in
upper case, a wrong pin, none, the right pin at a name the leaf lacks,
the kept CA, another node's CA — and a verifier that accepts the pin
without verifying the leaf, put in on purpose, turned the first red.

Still open:

- **`curl | sh` is outward-facing.** It is the convention and it is
  convenient; it also defines how this product is distributed. Not
  decided, so the console does not print one: it shows `wabot-deploy
  join <token>` and says the other machine has to be a node already.

## Phases

| | Phase | Delivers | State |
|---|---|---|---|
| 0 | Model | `node`, `authority`, `claim`; the claim rule | **done** |
| 1 | Enrolment | Token, `join`, keys, B recording A as authority | **done** |
| 2 | Overlay | Spike, then a real session. `doctor` proves it | **done** |
| 3 | Errand: host | A queues a deploy on B | **done**, in the wrong place |
| 4 | Replicas | A service is *n* placements; the container id carries the index | **done** |
| 5 | Placement | The form moves to the service; provenance, read-only, eviction | **done** |
| 6 | Reporting | The poll carries each replica's state back to the node that placed it | **done** |
| 7 | Errand: edge | The owner picks public nodes to serve a name; they claim it, get the certificate, and proxy to the replicas | **done** |
| 8 | Consent | What a join requires and offers, per capability, shown before it is spent | **done** |
| 9 | The channel | A verified call *to* a private node over the overlay, and the doorbell on top of it | **done**, verified on the nodes |
| 10 | The direction that had no path | An errand addressed to a node's own row, and to its authority | **done** |
| 11 | Managed nodes | A node's version travels; another node may keep it up to date, restart it, back it up, and read its copies' logs. And a node may own nothing at all | **written** |
| 12 | Groups | Health and failover across the upstreams of one name | |
| 13 | Paths that come back | A tunnel that died is noticed, and repaired by the node that can repair it | **built** 2026-11-23 and run between the two VMs; not yet met on node-l1 |
| 14 | One way to start a copy | Every copy of a plain service, this node's included, starts from the same instruction through the same executor | **built** 2026-12-09 and run between the two VMs |
| 15 | Engines through the same door | A database's and a store's copies, the same way | **built** 2026-12-09; a database run between the two VMs, a store not |
| 16 | One way to answer for a name | A name's route is made from one instruction on every node serving it, the owner's included | **built** 2026-12-09 and run between the two VMs |

The table used to number Groups 10 while the prose below called the
direction-with-no-path phase 10. The prose is what anybody cites, so the
table follows it.

Phases 4 to 7 are **verified between the two nodes** on v0.6.6 — see
"What the nodes said about 4 to 7" below, and the seven fixes it took.

Phase 3 worked and was in the wrong place — its form lived on the
*node* page, pick a service and send it there, while the goal put it on
the *service* page: how many replicas, and where each goes. Phases 4 and
5 fixed that, and **the old form is now gone**, which took longer than
it should have: it stayed for three phases after the thing that replaced
it.

Leaving it was not harmless. It queued a `host` errand with `slots:
[1]`, and a receiving node reads that list as the whole of what it runs
for a service — so pressing it on a node already holding slots 2 and 3
would have stopped those and left it slot 1, silently. And for a managed
database it sent the wrong *kind* of errand entirely: a plain container,
no volume, no engine row, initialising into a layer thrown away at the
next deployment. It would have looked like it worked.

What used to be phases 4 and 5 — an edge routing a name to a container
elsewhere, then groups — is still two, but both moved and the first one
grew: an edge is now anything the owner picks from the public nodes on
the network, and a name reaches *the replicas of a service* wherever
they are, with one of them being local not a special case.

The spike is done and it reversed the overlay decision above. The
interface comes up from the `node` table at every start and whenever a
node joins or is enrolled, and `doctor` reads the peers back **from the
kernel** rather than from what this process asked for — the question is
whether packets move, and the only thing that knows is the kernel.

**Verified between the two nodes** on v0.3.1. Both claims held: creating
the interface over netlink autoloaded the `wireguard` module with no
`modprobe` anywhere, and the Alpine node's handshake reached UDP 51820
on the public one. ICMP and TCP-with-TLS both cross, at 18 ms.

The asymmetry works as designed. The public node has no endpoint
configured for the private one — its `node` row has none to give — and
WireGuard learned `172.104.24.252:51820` from the handshake that
arrived. Nothing guessed an address the NAT owns.

One thing to know before phase 3: a request to `https://10.42.0.2` over
the overlay answers **404**, because the edge on the far side routes by
hostname and a bare address is not one of its names. That is the edge
working, and it is why an errand that hosts a container will proxy to
the container's port on the overlay rather than through the far node's
edge.

## Two things not to discover late

Both were phase 3's, and both are now decided.

**Images live where they were pushed.** The private node **pulls from
the authority's registry** — one of the three originally listed, and the
one that reuses the direction that works: it already reaches the
authority over a certificate it trusts. The errand carries the image
reference and a credential; the image moves only when something needs
it, and only the layers that are missing.

The pull path had no way to carry a credential — `resolver: Default`,
so an authenticated registry answered 401. containerd's transfer API
offers two ways in: a stream it makes auth callbacks on, and a flat map
of headers. The stream is for interactive and token-exchange flows; a
static `Authorization` is what a registry reading Basic credentials
wants and is the whole of what this needs.

The cost of a static header is that containerd sends it to whatever host
the transfer talks to, **including one it was redirected to**. That is
safe here because the registry being pulled from is another
wabot-deploy node, which serves blobs out of its own content store and
redirects nowhere. It would not be safe against a registry that hands
blobs off to object storage, and the note is in `runtime::images::pull`
so it is read before somebody points it at one.

The credential is stored per **registry host**, not per service: every
service whose image lives on the same node authenticates the same way,
and per-service copies would be one secret duplicated per deployment
with nowhere to rotate it. Same shape as `~/.docker/config.json`, for
the same reason.

**And that shape is why a project can have a registry host of its own**
(migration `0065`). A token is a project's, and one host held one of
them: on a laptop `docker login` with one project's token logged out of
every other, and on a far node holding copies of two projects the second
project's errand replaced the first one's credential — which 0.31.0
patched by sending a token whenever the last one sent was another
project's. A project with its own name is pushed to under it, names its
images under it whatever host the push came through, and its copies
elsewhere are pulled from it, so both the laptop and the far node keep
one credential per project and nothing replaces anything. The name is
routed to the registry alone, never the console, and takes only that
project's tokens. Projects without one keep the node's name, and the
re-sending stays for them.

**Deploying is local, and stays local.** An errand is an *instruction*,
not a job. The node that collects one writes its own local job for it,
so the queue never stops being per-node and job routing never appears.
`deploy` still talks to *this* node's containerd, on whichever node that
is.

**A fourth, found while wiring it:** the node that collects errands has
to authenticate *itself* to the authority, so it needs the secret it can
present — not a hash it can only compare against. The plan had the
authority delivering, which put the hash on the right side; collecting
inverts it. Migration `0018` adds the clear copy on the collecting side,
and it is null for any node that joined before — those re-join, which is
one paste. `is_authorised` is still unused for the same reason: nothing
arrives from an authority to be authorised.

**And a third, which the phase surfaced rather than the plan:** the
authority cannot reach a private node over TLS. B has a self-signed
certificate for a name, not for `10.42.0.2`. The direction that works is
the one enrolment already proved — B reaches A over a publicly trusted
certificate — so **B collects its errands rather than A delivering
them**. The authority still decides; the model is who gives orders, not
who dials. That also means the overlay is not in the control path at
all: it is a data plane, and its reason for existing is phase 4, where
an edge must reach a container on another node.

**Images live where they were pushed.** The registry is per node, and a
private node needs the image to start the container. Either you push to
each, or the registry replicates, or private nodes pull from a public
one's. That is design, not detail.

**Deploying is local.** `deploy` talks to *this* node's containerd. An
errand to host something has to run its job on the target node, so the
queue stops being purely local and job routing appears.

## Where phase 1 stopped

`migrations/0016_enrolment.sql` and `src/network/` — `keys`, `overlay`,
`enrolment`, `token`, `call`, `api`, `join` — plus `wabot-deploy join`,
the nodes page at both ends of the exchange, and a `network` section in
`doctor`.

The model is real rather than described now: `install` and every `serve`
write the self row, the console lists that table instead of a synthetic
list of one, and `node::all()` is gone. What still carries an
`allow(dead_code)` is only what a later phase consumes, each naming its
phase — `is_authorised` and the claim rule for phases 3 and 4, and the
private key for phase 2.

**Verified between the two nodes**, on v0.3.0, installed at both ends
by the updater — which also exercised that path for the first time,
migration and all, including on OpenRC. The Alpine node joined from its
own console, holds `10.42.0.2`, and lists the Ubuntu one as an
authority; the Ubuntu one lists it back.

Three things only the nodes showed:

- **A row about another node describes the relationship, not the
  machine.** The Alpine node answers to a name and has a real
  certificate, so its own page said *public* — correctly — while the hub
  listed it as *private* at the same moment. Both rows were right and
  the pair was nonsense: the hub does not know what that machine is, it
  knows it has nothing but an overlay address for it. Fixed as wording,
  deliberately not as data. Having the joining node report an endpoint
  would make the two agree and would store, on the hub, an address it
  must never use for an errand — the overlay is the way it reaches that
  node — which is a phase 3 bug waiting to be written.
- **`doctor` contradicted itself.** It printed the config file's domain
  under `configuration` and the stored one under `network`, and those
  differ on any node renamed from the console — which is most of them,
  since the file keeps whatever `install` was first given.
- **This node was the second card**, because the list was ordered by
  name alone. It is the row every other row is compared against.

And one still open: nothing pings a joined node, so its badge says
"Joined" and never changes. `last_seen_at` is written once, at the join.
The first thing phase 2 makes possible is for that to mean something.

## What phase 7 decided

A name is served by **a set of public nodes**, chosen on the service
page by the node that owns the service — the same hand that decides
where the replicas run. Not one edge: several, because a name that
survives one node going away is the point, and choosing them one at a
time is the same choice made worse.

`service_edge` is the choice (migration `0023`), and it is keyed by
`(hostname, node_id)` rather than by service, because the constraint
that matters is that **one name has one authority**. The receiving node
claims the name before it serves it and refuses a second authority
asking for the same one.

The errand carries **one upstream entry per replica**, not per node.
That is the whole of the load balancing: the edge picks by turn, so a
node running two copies appears twice in the list and receives twice the
requests. Nothing weights anything; the weight *is* the repetition,
which means a replica moving or dying changes the share without anything
recomputing a ratio.

Each entry is the node's **overlay address and a port bound to it** —
`replicas::overlay_port`, from a range disjoint from the published one.
Never the container's own address: that is on a CNI bridge whose subnet
is identical on every node, so `10.88.0.3` names a different container
on each machine reading it. The containers stay where they are, on the
private bridge, reachable only through the port their own node opened on
the overlay.

Three things follow that are easy to get wrong:

- **A node dropped from the list has to be told.** It keeps answering
  for the name, with a certificate, until an errand says otherwise, and
  nothing else in the system would notice. `edges::set` returns exactly
  who was dropped so the caller cannot forget; an empty upstream list is
  the instruction to release the name.
- **The list is re-sent on every placement change**, not only when the
  set of edges changes. A replica that moved is a different upstream
  list, and an edge holding the old one proxies to a container that is
  not there.
- **A replica with no overlay port is left out.** It has reported none,
  so nothing can reach it. An invented address there is a request that
  hangs rather than one that fails over.

## What the nodes said about 4 to 7

**Verified between the two nodes on v0.6.6**, and it took seven fixes to
get there. Every one of them was invisible to a green suite for the same
reason: in a test both ends are one database and the rows are the ones
the test wrote, so nothing ever exercises what one node *knows about
another*.

The measurement that matters, on a service owned by the Ubuntu node with
two copies on the Alpine one and a third at home — packets into each
container's own interface, read from its netns, over 60 requests:

| | replica | packets |
|---|---|---|
| Alpine | slot 1 | +51 |
| Alpine | slot 2 | +51 |
| Ubuntu | slot 3 | +54 |

**1.89 : 1.** The node holding two copies takes twice the traffic, and
nothing carries a weight — it appears twice in the list. Per replica the
split is even, which is what makes the ratio fall out on its own.

The isolation held with it: the local copy is reached at its bridge
address, the remote ones only at `10.42.0.3:30000` and `:30001`, ports
bound to that node's overlay address. No container has anything open to
the world.

The seven, in the order the nodes gave them up:

1. **A joined node is recorded as private** — correctly, by the rule
   enrolment follows — so `may_be_edge` was false and the picker could
   never offer it. Reachability now travels on the report.
2. **A replica that moved kept running where it left.** Reconciliation
   only ever starts things, on purpose, so the stop belongs where the
   decision is made.
3. **The fix for (1) shipped dead**: the report was skipped when it
   carried no replicas, and a node holding none is exactly the one never
   chosen as an edge.
4. **A copy placed elsewhere had no way in.** The console filled the
   errand's port with `None` always, the receiving node made a service
   with no port row, and the overlay port was opened only for a port
   with a hostname *here* — which a derived service never has.
5. **A service running entirely elsewhere is not a failed deployment.**
   The job retried it for ever, once every fifteen seconds.
6. **Routes were not recomputed when the last copy left**, because the
   deployment that recomputes them was correctly skipped.
7. **Nor when a report arrived** with the port a copy answers on
   elsewhere — the deployment that would notice runs on the other
   machine.

Six of the seven are the same shape: **derived state that nothing
recomputes when its input arrives over the network.** On one node the
local reconciliation covered it. With two, the input comes from outside
and nobody was listening.

**Still not run once:** choosing another node as an edge. Everything
under it is verified — the claim, the errand, the route, the release —
and the button itself has never been pressed.

## Phase 8: what is required, and what is offered

Authority is directed, and until now it was also **whole**: joining
granted the enrolling node everything it might ever ask for. That was
never stated as a decision — it fell out of there being only one kind of
errand — and the moment there were two it started lying in both
directions at once.

The Alpine node showed it. Its console offered the Ubuntu node as an
edge for a service of its own, wrote the row, queued the errand — and
the errand will sit there for ever, because Ubuntu takes orders from
nobody. The page says "served by Ubuntu". Nothing is. Nothing ever
will be.

The fix is not to hide nodes that cannot be told. It is to say **what
is being asked for and what is being given**, at the moment the two
nodes agree to know each other:

- The node minting a token declares what it **requires** of the joiner
  and what it **offers** to it.
- The joiner, spending the token, is shown both lists **before** it
  commits, and accepts or refuses. A join is not a click on a token; it
  is a click on a sentence somebody can read.
- Each side then holds only the grants it agreed to, and either can
  revoke one without revoking the rest.

### A capability is a property of the node first

Before it is something one node grants another, it is something the node
**provides at all — to anybody, itself included**. That layer came out
of Jorge's reading and it simplifies rather than adds:

- **Private stops being a category.** A private node is a node that does
  not provide `edge`, which covers the one that *cannot* — no address
  the world can dial — and the one that *will not*, with a perfectly
  good address it has decided not to expose services from. There is no
  "private" switch and there must never be one: naming it that would
  make the other switch look like something else.
- **A node can provide no `host` either.** Small and cheap, owning its
  projects and placing every copy on machines with more room. It is not
  a placement target for its own services, which is exactly what "prefer
  to host elsewhere" means.
- **`Kind` stays derived, never trusted.** Providing `edge` requires the
  endpoint, so a setting can only ever *reduce* what a node claims — no
  switch can make a node look reachable when it is not, which is why
  `Kind` came from the endpoint in the first place.

A capability the node does not provide cannot be granted to anyone. So
the grant negotiation below is bounded by this, and a token cannot offer
what the node has turned off.

### The capabilities

Small on purpose. Each one is a thing one node can ask another to do,
and each is refusable on its own:

| | What holding it lets the other node do |
|---|---|
| `host` | Place replicas of its services here, and pull the images to run them |
| `edge` | Ask this node to answer for one of its hostnames |

`host` carries the registry pull with it rather than being a third
capability: a node that may run your containers must be able to fetch
them, and a grant that cannot be used is not a smaller grant, it is a
broken one.

### What it changes

- **The selectors stop lying.** The placement selector offers nodes
  that granted `host`; the edge picker offers nodes that granted `edge`,
  plus this node itself, which needs no grant to instruct itself.
- **A refusal is visible.** A capability not granted is shown with the
  reason and the way to ask for it, rather than the node quietly not
  appearing — the difference between "there is nobody" and "I did not
  ask them".
- **Revoking is partial.** Today revoking a node's grant is all or
  nothing. A node that will serve your names but no longer run your
  containers is an ordinary thing to want.

Existing joins are backfilled with **both** capabilities. They work
today, and a migration that quietly took something away would break a
running network to make a table tidier.

### The one thing to get right

The joiner has to see the terms **before** the token is spent, which
means the terms travel with the token rather than being asked for
afterwards. A join that showed the terms after committing would be a
consent screen for a decision already made — which is worse than no
screen at all, because it looks like one.

### What revoking turned out to need

Phase 8 built consent and did not build its opposite. Withdrawing
`edge` from a node left behind everything that consent had produced: the
claim on the name, the proxy route, and an ACME order repeating twice a
day for a name the node would never answer for again — against an
authority that locks the account after five failed authorizations. Found
by revoking one on a real pair of nodes, and measured five minutes later
still answering an http-01 challenge for it.

Three causes, each sufficient on its own:

- **The grant was checked before the errand was read.** So revoking it
  blocked the empty-upstream errand that exists to release the name: the
  owner detected the drop, correctly sent the withdrawal, and the node
  refused it — `this node has not agreed to 'edge' for that node`. A
  withdrawal needs no permission. Consent is for taking work on, not for
  putting it down.
- **Nothing convergent released the claim.** The withdrawing errand
  arrives only if the other node is still there, still knows and still
  reaches this one — and a node revoking a grant is quite often doing it
  because one of those stopped being true. `release_ungranted` runs at
  boot beside the other convergent passes and asks only about now: a
  claim whose authority does not grant `edge` today is a claim to
  release, however it was made.
- **Nothing ever deleted an errand-written route.** `retain_proxies`
  skips a row with no `service_id` deliberately — pruning it would take
  somebody else's name off the air every time anything deployed
  locally — and `forget_control_plane` touches only control-plane rows.
  A proxy row with no service was in neither set, so even the
  *successful* withdrawal path had been leaving the route behind since
  phase 7. `routes::forget_for_other` is scoped to exactly that shape.

The lesson generalises past this feature: **every switch that grants
needs the path that ungrants tested with it.** All three of these are
the same omission, and none is visible from the granting side — the node
that revokes sees its own table change and assumes the rest followed.

### And changing a grant after the join

The grant itself had the same blind spot, in one direction. What a
member grants its authority travels on every report, so the authority
hears a change within one interval. What the **authority** grants the
member travelled once, in the join token, and was never sent again: an
authority that granted a member `edge` afterwards was never offered for
a name on that member, and one that withdrew `host` would have gone on
being sent copies it refused. Reported by Jorge on 2026-11-07, granting a
joined node `edge`.

The authority cannot dial a member, but it answers one every fifteen
seconds, so the answer to a report now carries what the authority allows
the reporter, and the member writes it on the authority's row. Saving a
grant rings the member, so it reports at once rather than on its next
pass. An authority too old to say leaves the member's copy alone, and a
member too old to listen ignores the answer: both ends need the release
before a change made on the authority reaches the member.

## What a stop turned out to need

Phase 8's lesson generalised the way lessons do: the *next* switch had
the same omission. Stopping a service took down the copies on the node
that owns it and said nothing to the machines running the others, so a
service the console showed as stopped went on serving traffic somewhere
else. Reported by Jorge from the console, with a copy `Running` on the
other node underneath a badge saying the service had never been
deployed.

Three things it needed, and the middle one is a decision rather than a
fix.

**A stop is not a removal, and the errand already had a way to say the
wrong one.** `slots: []` means "take this service off that machine" and
deletes the rows there — right for a placement that moved, and total
loss as a way to say "stop". So the intent travels beside the placement:
`Host.running` and `Standby.running`, defaulted to true, because every
errand that has ever been queued asked for a deployment. `false` stops
what that node holds and keeps it, so starting the service again is a
matter of saying so rather than of placing every copy a second time —
which for a database is the difference between a restart and a base
backup over the network.

**Stopping needs the same permission as placing.** The phase 8 rule was
that a withdrawal needs no permission, and it does not carry over: an
edge errand with no upstreams asks a node to *stop answering for a
name*, where this one reaches into the node and stops processes. Jorge's
question was the right one — if stopping needed no grant, an authority a
node had shut the door on could still reach in. So `carry_out` checks
`host` for every host errand, stop included, and the placement dispatch
skips a node that no longer allows it rather than queueing an errand it
would refuse for ever.

**Which reopens the hole phase 8 closed, so the node closes it
itself.** A node that revokes `host` can no longer be *told* to stop
what it is running, and those containers would run for ever.
`Deployer::evict_ungranted` runs at boot beside `release_ungranted` and
asks only about now: a service whose origin no longer grants `host` —
or `store`, for a database, since keeping somebody's data and running
somebody's container are different favours — has its local copies
stopped and **evicted**. Evicted rather than stopped, because somebody
did throw them out: the row is the tombstone that says so, and the next
report tells the node that placed them to stop asking. It is also the
first caller `replicas::evict` has ever had, which is worth noticing —
"evictable there" was in the model and in the reports before anything
on the node could do it.

The dispatch itself is derived and queued only when it differs, on the
subject `placement:<service>`, which is the shape `dispatch_standbys`
already had. So `stop` reaches a node that answers and the boot pass
reaches the one that did not, and between them an instruction arrives at
a machine that was off — the only way it ever does.

### And what the badge was saying

`observe_service` answers about *this* machine, so a service placed
entirely on other nodes read as `Absent`, which the badge renders as
"Not deployed". It is deployed; it is running; it is not here. Two
answers now, because a page must not invent an outcome nobody reported:
`Running elsewhere` once some copy has reported an address, and
`Waiting for that node` until one has — the same distinction the replica
table already drew one card lower. The action beside it is `stop`, which
is what the owner of a service running on somebody else's machine can
do about it, and which only became true with the errand above.

Deploying one had been refused outright — `has no replica on this
node` — so the one thing its owner could not do was start it again after
stopping it. `deploy` returns `Option<Ipv4Addr>` now, `None` being "no
copy here", and tells the holders instead of refusing.

## Two things a node found in an afternoon, both invisible in a test

Jorge asked whether the database and its replicas were actually working.
They were — two standbys `streaming`, a write round trip present on both
copies in seconds, both refusing writes, `sslmode=verify-full` against
the owner-qualified name working on either. What the afternoon turned up
was underneath.

**A report that says the same thing is not a change.** `api::record`
answered `true` whenever it *wrote*, without comparing against the row.
A node reports every fifteen seconds and almost always repeats itself,
and `true` means "something moved" — so the authority rebuilt its route
table, rewrote every local container's `/etc/hosts` and woke the
certificate loop, every fifteen seconds, for as long as both nodes were
up. Measured on the Ubuntu node: 41 rebuilds in ten minutes, and an ACME
loop that never once reached its twelve-hour wait because the doorbell
kept resetting its backoff to sixty seconds. The comment above the call
site said exactly what should happen and the code did the opposite,
which is the most expensive kind of comment.

An eviction had it too: `evict` is a no-op on a row that already carries
the timestamp, and the far node goes on reporting a copy it evicted for
as long as the row is there.

**A restart cost the overlay a minute of silence, and the standby's
replication with it.** Nothing takes `wabot0` down when the process
stops — the interface, its address, its peers and the kernel's live
sessions outlive the binary, and so does the port mapping into a
container, which is iptables. So while a node is being replaced, packets
between two containers on different machines keep moving with nothing
running to carry them. The only thing that can break that is
`tunnel::apply`, and it did: `configure_interface` sets `ReplacePeers`,
so the kernel drops every peer with its session keys and — for a peer
this node did not dial — the endpoint it had *learned* from the last
handshake. A public node configures no endpoint for a private peer on
purpose, so after every restart it held a peer it could not send to and
a session it could not read, until the other end noticed and started
again: 30 seconds of drain plus up to 25 more, against a
`wal_receiver_timeout` of 60. It fired every time, on a tunnel nothing
had asked to change.

So `needed` compares first and a start that changes nothing tells the
kernel nothing; a peer that *has* changed is set on its own, which
leaves its neighbours' sessions alone.

**Getting that comparison right took the node twice.**

And what made both findable was making the decision speak. **A
comparison that returns a `bool` cannot say what it decided**:
`tunnel::difference` names the field it disagreed on and the caller logs
it, which turned "the overlay changed again" into `field="endpoint"` —
one line, and the cause stopped being a guess. The quiet case says so
too (`the overlay interface already matches`), because a rebuild that
did not happen leaves no other trace.

**And the first fix was the wrong one.** The keepalive looked like the
culprit, and teaching the comparison to ignore it would have buried the
real cause for good. What survived that detour: a peer this node does
not dial says **nought rather than nothing**, because `configure_peer`
writes what the peer carries and an unset field asks the kernel to keep
what it has.

- **A private key read back from the kernel is not the one in the
  database.** WireGuard clamps a secret when it takes it — `[0] &= 248`,
  and the top two bits of `[31]` — and `Key::generate` does not. So
  comparing the bytes concluded the interface belonged to somebody else
  and rebuilt it at every start: the precise failure the comparison was
  added to prevent, reintroduced by the comparison. Public halves are
  compared now, which the clamp does not change, and which is the honest
  question anyway — whether this is the same identity, not whether two
  encodings match.
- **Nought is not nothing, except in a keepalive.** The kernel hands
  back `0` for a peer configured without one, so comparing the options
  directly called every peer on a public node different, every start.

Neither was findable from here. What made them findable was giving the
decision a voice: the rebuild says *why* — `reason="a different private
key" keyed=true` is what named the first one — and the quiet case says
so too, because "the overlay interface already matches" is the line that
proves a deployment did not cost anything.

**Verified on both nodes**: 41 route rebuilds in ten minutes became 2,
both of them at boot; both nodes report `already matches` on restart;
and the remote standby's replication session survived three consecutive
deployments, its `backend_start` unchanged across all of them.

## Phase 9: the channel, and the premise that was false

Everything above this is built on one sentence, which is in `collect.rs`
and in the phases above it: *nothing can dial in to a private node, which
is the reason private nodes exist.* It is true of the public internet. It
is **false of the overlay**, and measured false — from the public node to
the private one, on the nodes this was designed for:

```
https://10.42.0.4/                          404 in 0.118 s
SNI deploy.alpine.tobaw.shop → 10.42.0.4    302 in 0.121 s, ssl_verify_result=0
```

Full certificate verification, 120 ms, into a node behind NAT with no
port forwarded. It is not even novel: it is what the edge has been doing
since phase 7 every time it proxies to a container on the private node.
The 404 is the honest answer to a bare address — a hostname is what the
resolver looks up, and an address is not one of its names.

So a whole class of design was ruled out for three phases by a premise
nobody re-measured. Errands are collected on a fifteen-second timer
because "the authority cannot reach the node", and the authority can.

### What this is for

The immediate reason is latency. An errand waits up to fifteen seconds
to be picked up, which is what makes the console's play control feel
broken: the work takes no time — measured at 0–2 seconds from queue to
carried out — and the waiting is all queue.

The lasting reason is that **a verified channel to a private node is a
capability, not an optimisation**. The first thing it unlocks is the one
the logs page already admits it cannot do: read what a copy on another
machine is saying. Today that page says "open the console of the node
holding it", because there was no way to ask.

### The piece that is easy to miss

A name is not enough. A private node with no domain has a self-signed
certificate, and a self-signed certificate for a name nobody trusts is a
name that **cannot be verified** — so requiring every node to have a name
buys nothing on its own.

What makes it work is that `edge::certs` does not issue bare self-signed
leaves: every node already has a **local CA**, in `local_ca`, created
once and kept, precisely so that a leaf can be reissued when the node's
names change without anybody re-trusting anything. The anchor exists. It
has never travelled.

### The shape

- **Every node has a name it always has, derived from its id** —
  `nd-pmmjr6xbsvjf.node`. Derived rather than stored: no column, no field
  on the wire, and no two places that can disagree. It needs no DNS,
  because the caller resolves it to the overlay address itself, which is
  exactly what `--resolve` did above. Registered in the certificate store
  like any other name, so the local CA issues a leaf for it — and never
  offered to ACME, which could not validate it and should not be asked
  to.
- **The local CA travels on the join callback.** That is the right
  moment: the authority minted the token, the callback is authenticated
  by it, so what arrives is attributable to the node that was enrolled.
  One column, `node.ca_pem`.
- **And it refreshes on every report**, beside `endpoint` and `allows`,
  for the reason those do: the answer has to travel. It also means the
  nodes already joined heal themselves rather than needing the re-join
  phase 4 demanded.
- **`call::to_node`** dials a node by its internal name, resolved to its
  overlay address, with that CA as the only root. Verification is full;
  nothing is accepted on the grounds of being inconvenient to verify.
- **The doorbell** is `POST /api/network/wake` on the node, whose whole
  body is nothing: it says "come and ask me". Guarded to a source inside
  the overlay, and rate-limited, because the worst a stranger who got
  through both could do is ask this node to do what it was going to do
  within fifteen seconds anyway. The errand itself still travels the
  other way, over the control plane, with the credential — the doorbell
  moves no data and needs no trust of its own.
- **Ringing lives inside `queue`**, not beside it. Twice today an
  instruction was correct and unsent because the *trigger* was the part
  left out; a doorbell that each call site has to remember is the same
  bug waiting.

### What it does not become

The pull loop stays, and not as redundancy. It is what delivers when the
tunnel is down, when the node was off, when the ring was lost — and every
one of those is ordinary. The doorbell is an accelerator, and a design
that treated it as the mechanism would be broken on exactly the day it
matters.

Nor does it become a push of the errand itself. A node collects its own
work and writes its own rows from it, which is what makes obeying local;
sending the instruction inward would move the queue onto the authority
and put two nodes' opinions in one place.

### What the nodes said

Verified between the two, from the public node into the private one behind
NAT with nothing forwarded:

| | |
|---|---|
| `doctor`, per known node | `channel   verified in 77 ms (answered 302)` |
| The doorbell, rung by hand | `200`, and the node reported back **127 ms** later |
| What that replaced | 10.1 seconds still to run of its fifteen-second cycle |

The 302 is worth reading: it means the request reached the *console*, which
redirected to the sign-in page. An earlier attempt answered 404 — from the
edge, by hostname, because the name had no route. Which is the shape of
every mistake this phase produced.

### Four halves, and none of them visible from the others

Every failure here was a piece that was individually correct.

- **The name was registered in one of the two places that build the node's
  own certificate.** The edge builds it at startup and the certificate
  loop's local refresh rebuilds it, each passing the whole list, so
  whichever ran last decided. The name lasted minutes. `certs::own_names`
  is now the one definition.
- **The name had no route.** The endpoint existed, the certificate covered
  it, the tunnel was up, and the edge answered 404 by hostname — so the
  request never reached the API and the 404 read as "that endpoint is not
  registered".
- **The resolver refused the name it was built for.** The `http` crate
  lowercases a URI's host and an id is mixed case, so the comparison never
  matched. It surfaced as `client error (Connect)` and nothing else,
  because hyper keeps the cause in the source chain — which is now printed
  in full, and is what named the next two problems in one run.
- **And the route table lowercases what it stores**, so a test looking for
  the mixed-case spelling found nothing that was, in fact, there.

The last two are the same mistake twice: a name normalised by whatever
touched it last. `internal_name` is lower case at birth now, and nothing
downstream has a decision to make.

### What is still unauthenticated, and why it is written down

The plan promised the doorbell would be guarded to a source inside the
overlay. A handler cannot see its caller's address — the framework builds
the server without `ConnectInfo` — so that guard is a change to
`wabot-rust`, not to this repository, and it is not pretended in the code.
What bounds the endpoint instead is that it carries nothing, does nothing
but shorten a wait, and will not do that more than once every two seconds.

The tightening, when it is worth it: the node mints a doorbell token at
join and the authority presents it. The anchor for that already travels —
this phase built exactly that road.

**Built in phase 11**, and not quite in that shape: the secret is derived
rather than minted, and it travels on the report rather than at join, so
a node already enrolled gets one without joining again. See below.

## Phase 10: the direction that had no path

Collection asks a node's **authorities**. That was the whole delivery
model, and it left a hole nobody had drawn: an errand addressed to *an
authority* was asked for by nobody. It sat pending for ever, and the
thing it asked for never happened.

Two shapes, both found on the test nodes rather than by reading:

- **A node's own.** Being an edge is a row like any other, including for
  the node that owns the service — so the console queues an errand
  addressed to this machine every time somebody ticks its own box. One
  was sitting on the Ubuntu node with an empty upstream list, which is a
  withdrawal that never withdrew.
- **A node's authority.** A service owned by the Alpine node, served by
  the Ubuntu node that enrolled it. Five days pending. The name was
  shown as served and answered by nobody.

The second is the one with no road at all. The first only needed
somebody to walk the one that was there.

### What each needed

**Its own:** `from_here` runs in the same pass, over the same
`carry_out`, and settles in the local table — there is no call to make
and no failure to tolerate. One thing had to give way: `node_grant`
records what this node agreed to do *for somebody else* and holds no row
for the machine it lives on, so a node's own errand was refused by its
own consent check. A node needs no permission from itself.

**Its authority:** the joined node hands it over. That direction always
worked — it is how a node joins and how it reports — so the errand goes
the way everything else from this side goes, on the enrolment secret,
before collecting.

### Queued on arrival, not carried out

The receiving end writes a row addressed to itself and rings its own
doorbell. It does **not** obey inside the handler, and that is the
decision worth keeping: the request can time out and be retried, and
obeying an errand writes rows, claims names and starts deployments.
Doing that work inside an HTTP handler makes a lost reply into a second
deployment. On its own pass it is exactly what every other errand this
node obeys already is — *obeying is local*, which this has said since
phase 3.

### The column the table never had

`node_id` has always meant "who it is for". There was no "who it is
from" because the answer was always the same. Now it is not, and the
asker decides two things obeying cannot guess: whether this node agreed
to that capability **for them**, and whose service the resulting rows
belong to. Carrying one out as though this node had asked itself would
record somebody else's service as its own.

`errand.from_node_id` is NULL for every row that exists today, and that
is exactly true of them.

### What still cannot be said

**How it went does not travel back.** The asker is the one that dials,
so there is nowhere to send the outcome — the far node carries the
errand out minutes later and the machine that asked has already hung up.
What the answer means is *queued*, and the errand is settled here on the
strength of that. A failure on the far side is visible on the far side.

That is the same shape as a deployment: `carry_out` queues one and
reports itself from `deploy::jobs`, on the next report. The road for the
outcome to come home is a report the *other* way, which is phase 11 if
anything ever needs it.

## A name may point at any node that can serve it

**The check was asking the wrong question.** The form that accepts a
hostname asked `dns::resolves_here` — "does this name point at *this*
machine" — and a service served from another node is what `service_edge`
has meant since phase 7. So exposing a service through the node that was
supposed to expose it was refused at the door. Reported by Jorge, on the
node, trying to do exactly that.

It resolves the name against **every node that could answer for it** now:
public, dialable, and — for a node that is not this one — one whose
`allows` says this node may ask it. Three things about the shape:

- **Each node is resolved by its own advertised name.** An endpoint is
  `{domain}:{port}`, never an address, because a node behind NAT cannot
  know its public one. So the comparison is between two sets of addresses
  that DNS produced, and no node is asked to know where it is.
- **What comes back is *which* nodes, not a yes.** Those are the rows the
  caller writes: `ports::create` used to record this node always, which
  for a name pointing elsewhere is a hostname stored, shown as served,
  and served by nobody. The list is the answer to "who can serve this",
  so it is the answer to "who is recorded as serving it".
- **The same check now guards the other door.** Ticking a node in "Nodes
  that expose the service" wrote a row and sent an errand without asking
  DNS anything, which produces the identical fault from the other side.
  One `edge_candidates` selector, asked in three places, because three
  copies of a rule about consent is how one of them goes stale.

### And the trap behind it: one name, several nodes

Several nodes answering for one name is the useful case — round-robin DNS
across two edges is load balancing nobody has to configure — and it is
**refused for a public certificate today**, on purpose.

An HTTP-01 challenge is fetched from one of the addresses the name
resolves to, and the token lives in the ordering node's own
`acme_challenge` table. With two edges, the authority has a fair chance
of asking the node that does not hold it. Each miss is one of five failed
validations an hour, and **the lock is per account**: one name on two
nodes would take every other name on the node down with it. So
`acme::ensure` refuses a name with more than one edge row and says so on
the page; the name is still served, on the local authority's certificate,
which `refresh_local` already keeps covering it.

### The challenge travels — built

The ordering node publishes the token to the other edges of that name
before asking the authority to validate, so whichever address is asked can
answer. **The certificate never moves**: each node orders its own, with
its own account and its own key, which keeps obeying local and means a
name simply has as many valid certificates as it has edges. What crosses
machines is a token that is public by design — it is fetched over plain
HTTP by the authority.

Five things it needed, and each is a decision:

- **The co-edges travel on the errand.** The overlay is a star, so two
  nodes enrolled by the same authority have never heard of each other and
  have no WireGuard session — the same wall the database standby hit, and
  the same fix: `errand::Edge` carries a `Peer` per co-edge with an
  address, a public key and *that node's authority*, because
  `call::to_node` verifies rather than merely encrypting and a private
  node's certificate has no public root.
- **Learned narrowly.** `network::learn_peer` fills in the address, the
  key and the CA and touches nothing else. `save` writes the whole row,
  which is right when a node reported about itself and would here turn an
  authority into a private node with no endpoint.
- **A secret per name**, minted by the owner in `edges::set` and handed to
  every edge on the errand that made them one. It authorizes exactly one
  thing: writing a challenge answer for that name. It is needed because
  the overlay authenticates the *channel* and nothing above it says who
  called — and an unauthenticated challenge endpoint is somebody else
  getting a certificate for your name. Compared in constant time.
- **Published before `set_ready`, and all or nothing.** `set_ready` is
  what starts validation; a co-edge that cannot be reached is an address
  the authority may still ask, so the order is abandoned instead. An order
  abandoned before it is ready costs nothing, where a failed validation is
  one of five an hour.
- **The old refusal narrowed rather than removed.** Several nodes for one
  name is fine now; what is still refused is a node that does not *know*
  its co-edges — the state an edge errand from a version without the field
  leaves behind. A deployment on the owning node ends it, and the message
  says so.

**Not verified between nodes yet.** The payload, the learning, the
endpoint's refusals and the guard are covered by tests; what has not run
is two real nodes answering for one name and Let's Encrypt asking the one
that did not order.

## The census: the star was never in the tunnel

`tunnel::peers` builds a WireGuard peer for **every** row in the `node`
table that has a key and an address. It does not filter to authorities, and
it never did. The overlay is a star because of what the rows *are*: a join
writes exactly one on each side, so a member knows its authority and
nothing else.

That has now been paid for three times in the same shape — the primary's
address travelling in a standby's errand, a hostname's co-edges travelling
in an edge errand, an errand handed upwards because collection only asked
authorities — and the authority had the answer all along: every report
carries the reporting node's endpoint, its capabilities, its usage and its
own certificate authority. Nothing ever asked it for the list.

`GET /api/network/roster`, collected in the same pass as the errands, on
the same credential. What it carries is **reachability**: an address, a
key, an anchor, and where to dial. Six decisions worth keeping:

- **Its own endpoint, not a field on the errands answer.** `call::errands`
  deserialises a bare list, so wrapping it breaks the wire in both
  directions during a mixed-version window — and an errand is *consumed
  and settled* where a census is state that is read again every pass. A
  node that cannot read the census still collects its errands, and an
  authority too old to have the endpoint answers 404 to it and is
  otherwise unaffected.
- **Members are the nodes this one enrolled, plus itself.** Not every row:
  an authority may have joined somebody else, or learned a co-edge, and
  handing those out leaks a third network into this one. A node the
  operator forgot drops out on its own.
- **Never `allows`.** That column is what a node permits *the reader*, so
  the authority's copy says nothing about what a member permits a sibling.
  A census that carried it would make `edge_candidates` offer nodes that
  never collect the errand — the fault the Alpine node had for an hour,
  silently. A member learned from a census has an empty grant set, and that
  is what keeps the control plane directed while the data plane meshes.
  Nor `usage`, a measurement that would make every census look changed;
  nor `kind`, which every writer derives from whether there is an endpoint.
- **An authority is healed, never described.** Only a missing anchor is
  filled in. Its endpoint is what `collect` dials on every pass, and on a
  node with two authorities the census of one would otherwise move the
  address of the other — each allocates from its own accounting.
- **An address another row holds is refused before it is attempted**, and
  the clash is written where a person will see it: `doctor` counts it as a
  problem. The unique index would have made the write fail, and catching
  that and warning is what the co-edge path did — a peer that never works
  with nothing saying why.
- **Nothing is deleted.** A member withdrawn elsewhere stays a peer here
  until somebody forgets it, and `AllowedIPs` is authorisation, so a stale
  key keeps the right to claim its own `/32`. Said out loud rather than
  tidied silently: pruning safely needs "every authority answered this
  pass", or a partition deletes peers.

And two things that came with it:

**The join answer carries the authority's anchor.** The relationship was
one-way and nobody had noticed: the arriving node sends its CA and the
authority stores it, so the authority can dial back — while the joiner
wrote `None`, so `call::to_node` refused the one node it should always be
able to reach. `doctor` reported it as "it has not reported since this
version" about the machine that had just enrolled it. Nodes that joined
earlier are healed by the census rule above, with no re-join.

**A name that is a private address is not an endpoint.** Found on the
network this is verified on. Before the console answered on this machine's
own addresses, the way in from another PC on the LAN was to name the node
`192.168.1.55` — and that made it *public*, with a `192.168.1.55:443`
endpoint its authority held as somewhere the world could dial: offered as
an edge for hostnames, sent WireGuard handshakes inside its own network,
and with a census it would have been handed to every other member as
reachable. A *public* address typed as a domain stays allowed, because it
really is dialable.

## Two private nodes on one LAN

The internet case has no answer and is accepted: `overlay_endpoint` sets an
endpoint only for a node that has one, and every writer keeps "endpoint
present ⇔ public", so if neither side has one nobody sends the first
packet. A relay through the authority would work and was refused — the hub
would decrypt the traffic and become a bottleneck — and hole punching is a
larger machine than this needs.

But on a LAN they are one hop apart, and the only thing missing was
knowing it. Each node reports the addresses it holds (`network::lan`, which
walks `getifaddrs` through `libc` — already a dependency, declared for
`linux_like` and `bsd`, so the same walker serves the musl node and a
developer's Mac and its filters can be tested off a node). The census
relays them, and `tunnel::peers` dials an otherwise-undialable peer at one.

Five things about it, and four are refusals:

- **A local address never becomes `node.endpoint`.** `may_be_edge` is
  "public and has an endpoint", so a LAN address there would make a
  private node an edge candidate and publish a hostname pointing at
  `192.168.1.10`. Its own column, invisible to `COLUMNS` and `save` —
  migration `0046` says why.
- **Nothing inside `10.42.0.0/16` is a candidate.** `wabot0` carries
  `10.42.0.x` and every project bridge carves a `/24` out of the same
  `/16`, so *every* peer's overlay address is "on a subnet this machine
  has": the naive rule points each peer's tunnel at that peer's address
  inside the tunnel. There is a test named after exactly that.
- **Nothing this machine holds itself**, or two sites both numbering from
  `.10` make a node dial itself.
- **A mask of nought is not a mask.** Nothing produces one today; the
  guard is for the day a second source arrives and a default route walks
  in as `0.0.0.0/0`.
- **And no keepalive.** The keepalive follows the NAT, not the dialling:
  there is no translation to hold open on a LAN, and its absence is what
  makes a wrong guess *silent*. Two sites that both use `192.168.1.0/24`
  will point at each other's addresses; with no keepalive and no traffic
  nothing is sent at all, and what shows up is a peer that has never
  shaken hands — which phase D now names rather than leaving to be
  guessed at.

**Churn is the other way round from what it looks like.** An address that
*moves* costs one `configure_peer` for that peer and nothing else — changing
an endpoint does not reset a session, that is roaming. One that
*disappears* costs nothing and leaves the old endpoint in the kernel,
because `holds` treats a wanted `None` as a match. That is deliberate, and
undoing it is the 45-second bug: an endpoint the kernel learned is not a
difference.

## What is happening with each node, said once

`doctor` printed the kernel's peers by public key and the rows by id and
address and never joined the two, so a row with no peer and a peer with no
row both read as silence. `tunnel::pair` is that join, above the Linux line
so it is pure and testable anywhere, and it is read by `doctor` and by the
console's attention card.

**An endpoint with no handshake is one this node configured.** The kernel
sets a peer's endpoint from configuration or from an authenticated packet,
and an authenticated packet means a handshake — so nothing has to be asked
about what this node *intended*, and the derivation costs one netlink read,
which is what makes it cheap enough for a page render.

Six states, and the distinction that needed `me`:

| state | meaning |
| --- | --- |
| `Session` | packets move; how long ago, and at which address |
| `Dialling` | configured here and never answered — **a fault** |
| `Waiting` | nothing configured, and that node can dial this one — healthy |
| `Nowhere` | neither can dial the other: two private nodes, not on one LAN |
| `Unexplained` | a key on the interface no row accounts for |
| `NotOnTheOverlay` | a row with no key or address, which `peers` skips |

A **public** node holding a private peer with no endpoint and no handshake
is healthy — that peer dials in, and that asymmetry is the design. A
**private** node in the same position has no path at all. Without `me` the
two are the same reading, and one of them is fine.

`doctor` counts `Dialling` and the address clash, and deliberately does not
count `Nowhere` or `Waiting` — the same rule it already follows for a node
with no overlay at all: geometry is not a fault, but it has to be named or
it looks like one.

## A service on a private node, served by a public one: five faults in a row

Asked for on the real network, and it did not work: a service created on
the private node, `nginx.node-1.tobaw.shop` pointing at the public one,
nothing serving it. It works now —

```
https://nginx.node-1.tobaw.shop  →  200, Let's Encrypt, verified
claim   nginx.node-1.tobaw.shop  ←  nd-SOjVWGkRNGsb
route   nginx.node-1.tobaw.shop  →  10.42.0.2:30001
```

— and getting there meant five separate faults, each of which hid the next.
**No test would have found any of them**, for the reason this file keeps
recording: in a test both ends are one database and the rows are the ones
the test wrote.

### 1. The instruction was never dispatched

The `service_edge` row was written by `ports::create` — which since the
DNS check names *the nodes a hostname actually resolves to*, and that can
be a machine which is not this one — and nothing told it. The port row and
the edge row were one millisecond apart, and the public node had never
heard of the name: stored, shown as served, served by nobody, which is the
fault that row exists to prevent, in the one direction it did not cover.

### 2. And nothing recomputed it

Edge instructions were queued by two console handlers and by nothing else.
A placement instruction has been recomputed on every deployment for
phases, with `queue_if_changed` keeping it quiet — an edge instruction went
stale the moment a replica's `overlay_port` changed and stayed stale until
somebody re-saved a form. `Deployer::tell_edges` sits beside
`tell_holders` now and is called by it, and **reconciliation dispatches at
boot whether or not anything needed restoring** — a boot where every
container is already running deploys nothing, which is exactly the state a
restart leaves.

One author for the payload, deliberately: both callers have to produce the
same bytes, because `queue_if_changed` compares them and two spellings of
one instruction would queue an errand on every event.

### 3. The grant the token offered was never written

A join token says what the minting node *offers*. The joining node writes
that down as `allows` and its console duly offers the authority as a place
to send a name — and **nothing ever wrote the matching grant on the side
that enforces it**. `node_grant` is what this node agreed to do, for whom,
and it is what `carry_out` reads. So an authority that offered `edge`
refused the first edge errand it was ever handed, about an agreement it
had made days earlier: `this node has not agreed to `edge` for that node`.

The join path records it now, and `network::honour_offers` restores it at
boot for the nodes that joined before it did — the enrolment row *is* the
agreement, so this asks about the thing rather than about the history. It
only ever adds: what withdraws a grant is the capability switch, read at
the point of use.

### 4. The refusal never travelled

The errand was accepted and *then* refused, and the reason stayed in a row
on the far side. "How it went does not travel back" is the phase 10 rule
and it stands for obeying — but **consent is checkable at the door with one
local read**, so `api::asked` checks it and answers 403 with the reason.
The errand stays pending on the asker, and the next pass tries it.

`errand::consent_for` is that map, in one place because it is now asked
twice and a door that disagreed with the obeying would produce exactly the
state this came out of. It keeps the rule that was already there: **a
withdrawal needs no permission** — an edge errand with no upstreams is
"stop answering for this name", and refusing the message that cleans up
leaves a claim, a route and a certificate order behind.

### 5. "Delivered" was read as "done"

The one that made the rest silent. `hand_over` settles the local errand the
moment the call returns 200 — all that means is that it arrived — and
`queue_if_changed` treated a settled row as carried out. So fixing the
grant changed nothing: the instruction was identical and finished, so it
was never sent again, through a restart and two deployments.

A node that **collects** its errands settles them over the wire with what
happened, so there a finished one really was carried out. An errand handed
**up** to an authority is only delivered, so it is said again at the next
event — a deployment, a placement, a boot, never a timer. One duplicate per
event on a far side where carrying it out is idempotent, against an
instruction that otherwise never arrives.

### And one that was burning ACME orders

The private node's *domain* was `192.168.1.55` — which was the only way
into its console from another machine on the LAN before the proxy answered
on this machine's own addresses — so the renewal loop asked Let's Encrypt
for it every sixty seconds, then every two minutes: `Cannot issue for
"192.168.1.55": Identifier type is DNS but value is an IP address`. The
DNS guard could not catch it, because `dns::lookup` parses a literal
through `ToSocketAddrs` and it "resolves here" by definition.
`wanted_names` drops any name that parses as an address now. The name is
still served, on the node's own certificate, where an address becomes an
IP SAN.

## Phase 11: the network managed from where it is administered

Everything above this makes a node's *resources* usable from somewhere
else — place a replica, serve a name, keep a copy. None of it makes the
**machine** manageable from somewhere else, and the gap was not subtle:
until this phase a node's own version did not travel at all. A console
looking at its network could not say which of its machines was behind,
let alone ask one to catch up.

### What it is for

One or more nodes from which the whole network is administered. Not
"control" in the sense the first sketch of this reached for — no remote
console, no proxied session, no delegated account. That design was
written down and rejected, and the reason is worth keeping: a capability
meaning *be the operator here* cannot be revoked in any useful sense,
because an operator can write itself another way in. Everything actually
wanted turned out to be smaller and to fit the roads that already exist.

### `manage`, and why it is one capability and not three

| | What holding it lets the other node do |
|---|---|
| `manage` | Install a release here, restart the service, take a backup |

An update already restarts the node, so splitting the restart out would
grant separately something the other one brings. And the bound is what
makes it grantable at all: it installs a release *this project
publishes*, reads no data, creates nothing, and touches no account. Not
backfilled onto existing joins, for the reason `store` was not — a node
that agreed to run containers last month did not agree to this.

### "Be on this release" is desired state, and that is the whole trick

An update travels as an ordinary errand, on the pull path that has
worked since phase 3, in both directions. Nothing new was needed for it:
no credential, no channel, no push. Because the instruction is
*convergent* —

- a node already on that release settles it as **satisfied**, at the cost
  of one string comparison and no network;
- a node that was off when it was asked converges when it comes back;
- and a node that restarts before it could settle collects the errand
  again, at which point it either is on that release or is not, and both
  answers are right.

That last point is what makes the ordering safe rather than lucky. The
install ends by replacing the process that would have settled the
errand, so the settlement can always be lost — **the guard is the
version, not the order.**

What cannot travel that way is how the install *went*: the errand is
settled before the binary is touched. So the report carries a line —
`node.update_note` — written from the run row on the machine that tried
it. Without it a failed download reads on the asking node as "asked for
v0.7.1, still on v0.6.6", which is true and no use to anybody.

Everything that can be refused **now** is refused now, while there is
still an errand to answer with: an unknown tag, a release with no build
for that machine, nothing to restart the service with, an update already
running. Those reach the asker on its own errand row. The same rule the
console's install button already followed.

### Restarting and backing up are events, and the ledger decides

`Kind::Command` is the other half and deliberately a different kind.
Nothing about restarting is convergent: asked twice it happens twice, and
the process it kills is the one that would have reported it done — so
being collected again is the ordinary path, not a corner case. The
errand's **id** is the idempotency key, written to `setting` before the
thing is done.

This is the one place in this codebase where the ledger decides rather
than records, and it is written in the code as an exception rather than
left to be discovered as one.

### A learned fact and a decision, on one row

Two columns, and they are not the same kind of thing. `node.version`
arrives on the report and follows the rule every learned column follows:
an absent field leaves it alone. `node.wanted_version` is written here,
persists after it is reached — "this network is on v0.7.1" is a sentence
somebody wants to be able to read — and is deliberately **not** written
by `save`, because `ensure_self` rebuilds this node's row from the config
at every start and would otherwise clear it on every restart.

The errand is derived from the column by `dispatch_versions`, which runs
when the button is pressed **and at every boot**, beside `honour_offers`
and the standby errands. Phase 7's lesson for the third time: derived
state that nothing recomputes reaches nobody the first time something
goes wrong.

### The chicken and the egg

A node older than this phase answers `Kind::Unknown` — "this node is
older than that instruction and does not know it". Which is exactly the
node somebody wants to update. **The first hop is manual**, with
`scripts/cross.sh` or that node's own console; after that the network can
keep itself current. The page says so rather than leaving somebody to
work it out from a refusal.

### Reading a copy's log on the machine running it

The logs page has said "open the console of the node holding it" since
phase 4, because there was no way to ask. Phase 9 built the road and this
is what it was for.

It needed the one thing phase 9 wrote down as still open: **a credential
for the inbound direction.** A member dials its authority holding the
secret its join token carried; nothing existed for an authority dialling
a member, and the doorbell is unauthenticated precisely because it
carries nothing.

- The secret each authority must present is **derived, not stored**:
  `sha256(key : authority_id)` from one key of the node's own. So the
  verifier keeps no copy to be read out of its database, can recompute it
  to hand out again on any report, and withdraws every one of them at
  once by rotating the key. A column of hashes would do the first and
  neither of the others.
- It travels on the report, which is already authenticated and already
  repeated — so a node enrolled before this learns it on its next poll
  rather than needing to join again.
- `api::caller` accepts **either** credential, because either node may be
  the one holding the copy. One endpoint, one road: the overlay.
- What guards the log itself is one local read — the service's
  `origin_node_id`. Not a capability of its own: reading what your own
  container wrote comes with having been allowed to run it, the way the
  registry pull comes with `host`.

The reading travels and the *sweep* does not: searching a log on another
machine means that machine scanning it, which is a decision about
somebody else's one core. Searching stays local, and the page says so.

**And it follows** (0.45.0, asked by Jorge on 2026-11-21: "reload to ask
again" was the one log in the console that did not move). The reading
asks with `follow` and comes back with the byte the holder would read
next; the page's stream then opens `POST /api/network/replica-log/live`
on the holder, guarded by the same `origin_node_id`, and hands its events
to the browser unchanged. They are written by `deploy::logs::follow` on
both ends, so a copy here and a copy elsewhere send the same event.

- **A stream, not a reading asked again every second.** Each of those
  would be a TLS handshake over the overlay and a walk of the service
  table on both machines, for a line or none.
- **Each event's id is the holder's offset**, which the browser sends
  back as `Last-Event-ID` when it reconnects and the owner passes on. A
  reconnect resumed from the offset in the page's URL before, and showed
  everything since a second time — on a copy here too.
- **The holder says it is still there** every fifteen seconds of silence,
  and the owner gives up after three of those without a word. Without it
  a tunnel that died mid-stream reads as a container with nothing to say,
  for as long as TCP takes to notice.
- **When it stops, the page says why**: an event with the reason and a
  five-second retry, shown beside "reconnecting" until a stream opens
  again.
- A holder before `errand::FOLLOWS_LOGS_SINCE` is read once, as before,
  and the page says to reload.

### And the doorbell, which phase 9 owed

`POST /api/network/wake` shipped unauthenticated and said so, because no
credential existed for a call *into* a node. One does now, so it asks the
caller who it is instead of believing the id in the path. A node too old
to present one is refused and its rings stop shortening the wait — the
whole cost, because the pull loop delivers everything within fifteen
seconds and always did.

It also fixes something the old check got wrong. It asked "is the caller
one of my authorities", and a **member** is not — so phase 10's handed-up
errands rang, were declined, and waited out the loop every time.

### Owning things is a decision, and it is not a capability

`capability::owns` is the switch that makes a node purely somewhere
resources live: no projects of its own, no services, no names —
everything it runs arrived on an errand and is administered from the node
that sent it.

It lives beside the capabilities and is deliberately **outside** the
`Capability` enum. Every variant of that enum is a thing another node
asks of this one, which is what makes a grant, a token term and a consent
check mean anything. This is a decision nobody asks for, so it has no
grant, appears in no token, and would be a sentence with no second party
in it on a terms screen.

Turning it off is **refused while the node still owns a project**. Those
projects would otherwise be in a state nothing can act on: not editable,
because the node no longer originates work; not evictable, because they
are its own and no other node placed them. Like a foreign key, and the
message names the count.

Accounts and the people page stay exactly as they are. A node with no way
to sign in is a node whose switch can never be turned back on and whose
`doctor` nobody can read — and the console is what somebody opens when
the network is the thing that is broken.

### What this phase fixed on the way past

**The capabilities form drew two checkboxes and the handler wrote three
settings.** So saving it turned `store` off in silence: the node stopped
being offered as somewhere a standby could go, and refused the errands
for the copies it already held. Nobody would have looked there. The card
is generated from `Capability::ALL` now and its words come out of
exhaustive `match`es, which makes the next one a compile error rather
than a discovery.

That fixes what will be written and not what was, so migration `0050`
deletes it. The reason it can: `store` has never had a control, so every
stored `off` for it is the handler's doing rather than an answer — and
unset means yes, which is what the node was doing before somebody pressed
Save. Only that key and only that value; a decision somebody could
actually have made is left alone, which is what the test asserts.

**Grants could only be written by a join.** Adding a capability to an
existing network meant re-joining every node — which is what `store`
needed, and would have been needed again here, and again for the one
after that. There is a form per node now. The withdrawal it writes is a
**row of its own**: `honour_offers` runs at every boot and re-adds
whatever the enrolment offered, so a withdrawal expressed by deleting a
grant would last until the next restart. Its own doc comment predicted
exactly that.

### What no test can reach

The same sentence as phases 4 to 7 and 10, and it is still true: in a
test both ends are one database and the rows are the ones I wrote.
Nothing here exercises a version arriving from another machine, an
install running on it, or a log crossing the overlay. It is verified on
the nodes or it is not verified.

## And what the nodes said about phase 11

Both on the pair, both Alpine, both on the identical artifact — verified
by `sha256` on each, and the private one installed through the public one
as a jump host, because a node behind NAT with nothing forwarded is
exactly what this network is for.

| | |
|---|---|
| The version travelling | `doctor` on the public node: `version   0.16.0` for the private one |
| The inbound credential | the derived secret presented over the overlay: a reasoned **404**, where nothing and a wrong secret both get **401** |
| A real remote log | the standby's PostgreSQL log on the private node, read from the public one — 3941 bytes, 200 |

The log is the one that had been written off. That page has said "open
the console of the node holding it" since phase 4.

### A node that stopped being public had no way to say so

Found by a line added to *ask* the question, and it had been true for as
long as the pair has existed.

The public node logged `the overlay's peers changed` at **every** start
while the private one logged `already matches`. What made it findable was
making the comparison name the field it decided on — `difference` returns
which one rather than a `bool`, and the caller logs it. The answer was
`endpoint`, and the row behind it said this:

```
nd-SOjVWGkRNGsb | 192.168.1.55 | public | 192.168.1.55:443
```

A **private** node, held by its authority as public, at the LAN address it
used to be named after — before the console answered on this machine's own
addresses and the workaround stopped being needed. Four consequences, and
the first three were invisible:

- `tunnel::peers` gave that peer an endpoint and a keepalive, so the
  public node aimed handshakes at `192.168.1.55:51820` — an address that,
  from a VPS, is somebody else's network entirely.
- The kernel relearned the real one from the next handshake, so every
  start wrote it and every handshake corrected it, for ever.
- `may_be_edge()` was true for a machine that can never answer: it was
  offerable as an edge for a hostname, with everything that follows from
  an ACME order for a name pointing nowhere.
- And a restart never left the overlay alone, which is the one thing that
  section of this document promises.

**The protocol always had the fix and nothing ever used it.**
`note_reachability` reads an *absent* endpoint as "an older node cannot
say" and keeps what it has, and an *empty* one as "I have none" — the
distinction is commented in the code. Nothing ever sent the empty one:
`report_for` built `endpoint` straight from `me.endpoint`, so a node with
none omitted the field and was heard as an old node. It sends the empty
string now.

And `note_reachability` refuses a private address outright, which is what
heals a row that already holds one rather than waiting for the other side
to be upgraded. It is the same judgement `ensure_self` makes about this
node's own domain — the two answering differently is how the pair got
here.

Measured after both: `keepalive off`, no endpoint, `10.42.0.2/32`, and
`the overlay interface already matches` on the public node for the first
time.

### And one thing that was almost the wrong fix

The first reading of that log line blamed the keepalive: the kernel held
25 s on a peer no version of the code could still ask for. The repair
looked like teaching `difference` to ignore it. It was written, and it was
wrong — the public node *did* want a keepalive, because it thought the
peer was dialable, and a comparison taught to ignore that would have
buried the endpoint fault under it for good.

What kept it honest was measuring again after the real cause was fixed:
the write of nought clears the keepalive perfectly well. What stays from
that detour is worth keeping — a peer this node does not dial now says
**nought rather than nothing**, because `configure_peer` writes the
attributes the peer carries and a field left unset asks the kernel to keep
what it has.

## A project's names reach the nodes it runs on — built 2026-11-20

Asked for by Jorge on 2026-11-19, alongside the isolation, in his words:
a service cannot reach a database on another node even when both are in
the same project. The model he chose was **by name**. A service writes
`orders` and reaches it wherever the copy runs, with no restart, no
renumbering and no change to who a database admits.

### What was true

`/etc/hosts` listed the copies a node holds, so a name with no copy here
did not resolve at all. Had it resolved, the isolation of the day before
(`docs/architecture.md` §10.20) drops anything from a bridge to the
overlay, and the address of a container on another node is not routable
from here in the first place. Two things were missing: a name, and a path
that does not reopen the overlay to containers.

### The shape

`infra::reach`, with its reasoning in the module docs.

- **A stand-in for each name that has no copy here.** It comes from
  `10.42.255.0/24`, which no bridge uses because a project's index stops
  at 254. Each project and name keeps its own (`stand_in`, migration
  0080), so the address in a container's hosts file does not move while
  the container runs. A name with a copy here keeps resolving to that
  copy, as it always did.
- **One `REDIRECT`**, from `nat PREROUTING -i wd-+`, sends any TCP
  connection to the range to a listener in this process on port 31100.
  `SO_ORIGINAL_DST` says which stand-in and port were asked for. The
  project is the bridge the connection arrived on, which is the address
  the redirect delivered it to. The kernel chose it; the container did
  not. The caller has to be on that same bridge.
- **The door**, port 31101 on the overlay address and bound to `wabot0`.
  Linux accepts a packet for any of its addresses on any interface, and
  the address a caller is judged by is only worth what WireGuard vouches
  for. The node carrying the connection knocks with one JSON line:
  project, service, slot and port. The door admits a node only if the
  directory names it, and only for a declared port of a copy that runs
  here. It then dials the copy from the host and answers `ok`. Only after
  that does anything the client sent reach the copy.
- **The directory** says which node runs which copy of a project, and who
  may knock. The owner derives it from its rows on every pass and sends it
  as a `Directory` errand to every node holding a copy, with
  `queue_if_changed`. A node that holds nothing of the project any more is
  sent an empty one, or it would keep opening its door for ever. A node
  keeps a directory only from the node that placed the project there,
  because the directory names who is let in.

The copy sees the connection arrive from its own bridge's gateway. That
address is what every engine here already admits as a neighbour: it is
how the node itself reaches a container. So `pg_hba.conf` and MySQL's
grants did not change, and a database's per-client view shows the
gateway rather than the far container.

### Why not the overlay ports

The edges, the standbys and the owner's forwards already reach copies
through ports that CNI maps on the overlay address. Reusing them would have
meant every copy of a project that spans nodes taking one, at its next
deployment, which for a database is a restart. A connection through one
of those ports arrives as the far node's overlay address, so every
engine's list of who may connect would have had to learn the overlay. And
a DNAT from a bridge straight to another node puts the container's packets
on the overlay, which is exactly what §10.20 closed. Here the node makes
the second connection, so nothing from a bridge crosses into the overlay
by this path either.

### Derived from the network, so recomputed

The directory is the kind of state this project's networked bugs have
always come from: derived from facts that arrive from other nodes, such
as a copy's node and a node's version, and recomputed by nothing when one
of them changes. The `reach` loop in `serve` therefore builds and sends it
every ten seconds and rewrites the hosts files after it. A file that has
not changed is not written, and an errand that says the same thing is not
queued.

### The version

A node older than `errand::DIRECTORY_SINCE` (0.44.0) has no door. Its
copies are listed nowhere, and it is sent nothing. It is still counted
as a member, because it holds a copy of the project; it simply never
knocks. **The constant has to match the release that ships this.** The
working tree is 0.44.0 for that reason. If it ships under another number,
the constant goes with it.

### What it does not do

- **TCP only.** UDP to a stand-in goes nowhere: a rule in
  `WABOT-PROJECTS` drops it.
- **A copy here is always preferred, and nothing fails over to a copy
  elsewhere.** A dead local copy is the watch's to restart.
- **Health, by trying.** Several copies elsewhere are tried in turn,
  starting at a different one for each connection. A door that does not
  answer `ok` within three seconds hands the connection to the next.
  That is more than the edge does today, and less than health checks.

### What the VMs said

On 2026-11-20, with `wabot-dev` the owner of `pushes` and `wabot-dev-2`
holding a copy of `whoami`. Two Postgres databases at 128 MB: `orders`,
"Runs on" `wabot-dev-2`, and `ledger` on `wabot-dev`. Every probe ran
from a container's own network namespace (`nsenter -t <pid> -n`), with
`psql` on the host using `hostaddr` set to the stand-in, `host` set to
the name the console gives, and the container's own `ca.crt`:

| From | To | Result |
|---|---|---|
| `pushes.whoami` on `wabot-dev` | `orders` (10.42.255.1), `verify-full` | logged in; client `10.42.1.1`, server `10.42.1.254`, not in recovery |
| the same | `orders-ro` (10.42.255.2) | the primary, since there is no standby; a write succeeded |
| `pushes.whoami.2` on `wabot-dev-2` | `ledger` (10.42.255.1), `verify-full` | logged in, once the leaf named its authority (below) |
| the same | port 22 of a stand-in, an unused stand-in | nothing |
| `other.probe` on `wabot-dev`, another project | both stand-ins, the names listener directly, both doors | nothing |
| `wabot-dev-2`'s host | `wabot-dev`'s door, knocking for `Other` | refused: "this project runs on no other node" |

**And it found a fault that was there before.** A container placed by
another node trusts two authorities from one file, its node's and its
owner's, and both are called `wabot-deploy local CA`. OpenSSL looks an
issuer up by name and stops at the first, so `verify-full` failed with
`SSL error: EVP lib` against a database signed by the second. It failed
against `orders` too, whose copy runs on the same node as the client and
needs no stand-in. So it was never about the path: it was about the file.
Leaves now carry an authority key identifier, and a stored leaf without
one is issued again (`certs::names_its_issuer`). The certificate pass
gives it to the running server within fifteen minutes, without a restart.
The name of the authority cannot be what changes, because every authority
already minted keeps its own and a join token pins it.
`docs/architecture.md` §10.22.

## Phase 13: a tunnel that dies comes back — designed and built 2026-11-23

Asked for by Jorge on 2026-11-23, after node-l1 lost node-0 for an
afternoon and only a packet sent by hand brought it back: the overlay
should recover from this kind of fault by itself. This section records what
happened, what the router was measured to do, every way the tunnel can go
down and whether anything brings it back today, and the design. Jorge
agreed to it the same day, and "What was built" at the end says where the
code went further than the design or differed from it.

### What happened

At 16:56 UTC node-l1's handshakes with node-0 stopped. node-l1 was up and
kept sending. node-0 kept the endpoint it had learned, `45.238.144.77:51820`,
and sent an initiation there every five seconds, because it always has
something for `10.42.0.2`. For 94 minutes node-0's connections page said
**Quiet** and its attention card said nothing. At 18:12 node-l1 was
rebooted, which changed nothing, and its `doctor` then said `NEVER SHAKEN
HANDS … DIALLING 209.50.48.176:51820`.

Neither node has `tcpdump`, so packets were read on node-0 with an
`AF_PACKET` socket in Python — `ETH_P_ALL`, or the outgoing ones are
missed. node-0 received **nothing** from node-l1. Single UDP packets to
node-0 narrowed it down:

| From | Source port | To | Arrived |
|---|---|---|---|
| node-l1's WireGuard | 51820 | node-0:51820 | no |
| node-l1, `nc` | ephemeral | node-0:51820 | yes |
| the Mac, behind the same router | 51820 | node-0:51820 | no |
| the Mac | 51821 | node-0:51820 | yes |
| the Mac | 51820 | node-0:51821 | yes, from `:51820` |

So the router dropped anything on that one pair of addresses and ports,
from any machine behind it, and let everything else through. The last probe
gave the router's external port 51820 to the Mac. node-0's next knock was
forwarded there and answered with port unreachable, and two seconds later
node-l1's initiation arrived from `:1024` and the tunnel came up. Until this
phase exists, that probe is the workaround: `printf x | nc -u -w1 -p 51820
<authority> 51821` from any machine behind the same router, or restarting
the router.

### What the router was measured to do

From the Mac, against a UDP echo on node-0:

| Mapping | Lifetime with nothing crossing it |
|---|---|
| New: one packet out, no reply | 5–10 s |
| Established: both ways for 30 s | 150–240 s |
| Established, with packets *arriving* every 10 s | never expired; still open at 270 s |

The keepalive's 25 s sits well inside the established lifetime. And
**packets arriving from outside keep a mapping alive**, so a public node
knocking at a stale endpoint keeps whatever the router holds there for as
long as it knocks.

### And what it could not be made to do

The fault was not reproduced. With a recorder on node-0, and a rule there
dropping its packets to node-l1 while a mapping expired:

| Provoked | Result |
|---|---|
| The mapping expires with both sides silent for 265 s | node-l1 back at once, from `:51820` |
| The same, then node-0 knocks alone at `:51820` for 66 s before node-l1 returns | back at once |
| node-l1 reassociates to the Wi-Fi (`iw dev wlan0 disconnect`) | the tunnel did not notice |

So it is not "the mapping expired and the public node kept knocking". The
state that blocked node-l1 appeared **during live traffic**, from the
address that had been working — node-0 knew `:51820` to the end — and it
survived node-l1's reboot. That fits a fast-path entry the router left
stale. Four access points broadcast that network: the router on 2.4 and
5 GHz, and another device on both. A roam is the likeliest trigger, and
nothing on node-l1 recorded one before the reboot cleared its kernel log.

**That changes which half of the fix matters.** The obvious repair was for
the public node to stop knocking, so the router could forget. But the
private node's own retries — every five seconds, on the same pair — can keep
that state alive just as well, and that cannot be measured without the
trigger. What *was* measured is that another source port goes through. So
the half that does not depend on what a router does is the private node
changing its port. The public node forgetting is hygiene, worth having for
its own reasons below.

### Every way the tunnel goes down, and what brings it back today

Read off the code and the nodes on 2026-11-23.

**Brought back by nothing but a restart:**

| Cause | Why nothing recovers it | What would |
|---|---|---|
| A router holds stale state on the pair, as above | nothing changes the port | a new listen port |
| **The node starts before its network.** `overlay_endpoint` cannot resolve the authority, logs it, and the peer is configured with no endpoint, so this node never dials | `ensure` runs again only when a census changes a row, and a census that says the same thing changes none | running `ensure` again |
| The authority's address changes | its name is resolved only inside `ensure` | resolving it again |
| `wabot0` is deleted or reset from outside — a test run as root reset it on the VM on 2026-11-14 | nothing recreates it | running `ensure` again |
| The dialler's clock goes back. WireGuard refuses an initiation no newer than the last one it accepted from that key | silent until the clock passes that moment, which after a clock that had run ahead can be days | the responder removing the peer and adding it again, which forgets the timestamp |
| Two nodes with different `overlay.port` | `overlay_endpoint` and `lan_endpoint` dial the other node at **this** node's port, so the two never meet | each node's port travelling with its row |
| The authority's name gains an `AAAA` and the dialler's IPv6 is broken | `overlay_endpoint` takes the first address and never tries another | the next address, when the path is dead |

The start before the network nearly happened that day. `wlan0` associated
17 s after node-l1 booted and the overlay was configured 7 s later. OpenRC's
`after net` waits for `networking`, and `udhcpc -b` goes to the background
when it has no lease yet, so `networking` can finish before there is an
address. Besides a census that changed something and the join, the only
caller of `ensure` is an edge errand that names co-edges (`serve_name`), and
only when one arrives.

**Brought back by WireGuard or by the design**, measured on 2026-11-23 or
already recorded here: the private node switched off or silent; its mapping
expiring; the router losing it while the public node knocks; a Wi-Fi
reassociation; its public address changing, which is roaming and needs only
the keepalive; its LAN address changing, and node-l1 has held four in
nineteen days; the public node restarting, 45–55 s, as "The overlay" says.

**Seen, not cured**, each worth a line in `doctor` rather than a repair: a
path MTU smaller than `wabot0`'s 1420 needs, on a route that drops
fragments; a key that changed on one side and has not reached the other; a
provider's firewall closing UDP 51820; a LAN numbered inside
`10.42.0.0/16`; conntrack full on the public node (node-0: 375 of 65,536).

**And a dead tunnel is invisible on the side that waits.** `pair` calls a
peer with any handshake a `Session`, whatever its age. The connections page
says **Quiet** past 180 s, and the attention card raises only `Dialling` and
`Nowhere`. node-0 spent 94 minutes like that.

**Found on the way: a node whose name resolves nowhere is held public.**
Both nodes record node-l1 at `node-l1.network.nubebasura.lat:443`, a name
that resolves neither from its LAN nor from node-0. So its `kind` is
`public`, it can be offered as an edge, and on node-l1 a peer with no
endpoint and no handshake would read `Waiting` — "it will dial me" — when
nothing ever will. `note_reachability` refuses a private address; it does
not ask whether a name resolves. That fix is its own, not this phase's.

### The design

One loop in `serve`, every 30 seconds. It reads the kernel once, which is
the read `pair` already makes for a page, and acts per peer.

**1. Judge by age, and only where age means something.** A peer with a
keepalive on either side renews its handshake within 180 s while the tunnel
works: the keepalive guarantees a packet every 25 s, the sender rekeys after
120 s, and WireGuard throws its keys away at 180 s. A handshake older than
that is a tunnel with no keys, and `pair` gets a state for it, `Stale {
since, at }`. A LAN pair has no keepalive and may be quiet for hours with
nothing wrong. It is judged only by never having answered, which is already
`Dialling`.

**2. The side that dials repairs its path, in two steps.**

- *At once*, `ensure`: recreate the interface if it is gone, resolve each
  dialled name again, and if the address has not moved, try the next one
  the name has. That covers the start before the network, the authority
  moving, the interface reset and the `AAAA`.
- *After three minutes with no path, and only behind NAT*, a new listen
  port, chosen at random from the ephemeral range, at most once every five
  minutes. A new source port is a new pair at the router, and the authority
  learns it from the handshake, as it learned `:1024` on 2026-11-23. "Behind
  NAT" means holding no public IPv4 address, which a node can see for
  itself. A node with a public address is dialled at its port by others,
  and keeps it.

The second step is where the cost is. `needed` rebuilds the interface
whenever the kernel's port differs from the config, so the next `ensure`
would undo a rotated port. And every dialler assumes the port it dials is
its own. So **the port becomes part of a node's address**: stored on its
row, sent with the census beside `lan`, and used by `overlay_endpoint` and
`lan_endpoint` for that peer. `learn_the_network` already calls `ensure`
when a row moves, so a LAN sibling dials the new port at its next pass. That
mends the `overlay.port` fault as well.

It needs a version constant, as `DIRECTORY_SINCE` was. A node older than it
dials a LAN sibling at its own configured port, so **a node rotates only
when every LAN sibling that dials it is at or past that version**. Its
authority does not dial it at all.

Whether `defguard_wireguard_rs` can change the port without dropping peers
is still to be checked. The kernel allows it: `WGDEVICE_A_LISTEN_PORT` on a
live device keeps its peers and keys. If the crate can only rebuild, the
cost is a LAN sibling's session for a moment. The authority's session is
dead already.

**3. The side that waits forgets.** A learned endpoint whose session has
been `Stale` for three minutes is dropped. That means removing the peer and
adding it again without an endpoint, because WireGuard has no other way to
clear one, and the session it loses is already gone. It forgets the
dialler's last timestamp, which is the only cure for the clock going back.
It stops five-second knocks at a node that is switched off, which node-l1
often is. And the page says `Waiting`, which is then true.

**4. It says so.** `Stale` is a concern on both sides, with the last thing
the loop did: "a new port at 17:02, because node-0 had not answered for
three minutes". A repair nobody can see is one nobody can trust or debug.

### What it does not do

- Two nodes behind NAT and not on one LAN are still `Nowhere`, with no
  relay.
- A network that closes outbound UDP.
- Anything on the "seen, not cured" list.
- Change the boot order. `after net` could become a wait for an address,
  but with step 2 the race costs thirty seconds at most, and an init script
  that waits for a lease is one more thing written for every init system.

### How it will be known to work

On the VMs, each fault in the first table that can be made there: a
resolver that does not answer while `wabot-dev-2` boots; `ip link del
wabot0`; the authority's address changed in `/etc/hosts`; a different
`overlay.port` on one of them; a clock set back. The judgement — `Stale`,
the escalation, "behind NAT" — is pure and sits above the Linux line, like
`pair`, and each of its tests is seen to fail with the fault put back.

The router's fault can be checked only on node-l1, when it happens again.
What can be said now is that its cure was measured: on 2026-11-23 a
different source port crossed the same router while 51820 could not.

**What ran on the VMs, 2026-11-23** (the VMs' clocks; `wabot-dev` the
authority, `wabot-dev-2` its member, both on one Lima network):

| Fault | What happened |
|---|---|
| `ip link del wabot0` on the member at 17:41:40 | the pass at 17:42:06 recreated it; a session 8 s later |
| On the member, `iptables` dropping only `:51820 → wabot-dev:51820` from 17:42:25 — the router's trap, made by hand | `STALE` at 17:45:09 (a handshake 188 s old); "dialled it again" at 17:45:36; at 17:48:06, the handshake 360 s old, "moving to a new port from=51820 to=52052"; a session within the same second. The authority stored `52052` from the next report and its kernel held `192.168.104.3:52052` |
| The member restarted after the move | `overlay up port=52052`, "already matches" — nothing rebuilt back onto the blocked port |
| The authority's name pointed at another address in the member's `/etc/hosts` at 17:48:55 | the pass at 17:49:05 dialled the new one, "this peer differs field=endpoint"; with the line taken out, the next pass changed nothing |

Not made there: a different `overlay.port` on one of them, which the
travelling port covers and a test asserts; a clock set back, whose cure is
the forgetting; and the forgetting itself, which the one network cannot
show — see "What was built".

### Decided

- The thresholds: three minutes before a path is dead, WireGuard's own
  180 s; five minutes between ports.
- The range: `49152–65535`, the one IANA leaves for dynamic use. Nothing on
  a node guards UDP — its own chain is SSH and published ports — and a band
  small enough to name in a rule is one a router can hold stale too.
- A node that moved does not go back to 51820. The port is part of its
  address now, and going back is one more move that can meet the same
  router.

### What was built

`infra::network::repair` is the loop, `infra::network::port` the port as
part of a node's address, and migration `0087` both columns. Where it
differs from the design above, and why:

- **It converges every pass**, not only when a path looks dead.
  `tunnel::converge` is `ensure` without its "already matches" line, and a
  pass that finds the kernel right tells it nothing. That one call is the
  repair for the start before the network, the authority that moved, the
  interface deleted and a peer missing from the kernel, with no rule for
  each. A name that stops resolving is said once and its return once, not
  every thirty seconds — node-0 holds node-l1's, which resolves nowhere.
- **A dialled address is kept while its name still gives it.** `choose`
  prefers what the kernel holds, so a resolver answering in another order
  does not move a working tunnel. A dead one steps to the next address at
  once and every three minutes after.
- **The version gate is a sibling having said its port**, not a constant.
  A node on this machine's own networks that has not said one is older
  than the field and dials the configured port; the same fact that makes
  a move safe is the gate. An authority older than this relays no ports,
  so no sibling of it ever moves.
- **"Behind NAT" is two facts**: no public IPv4 among the node's own
  addresses, and its own name, if it has one, not resolving. node-l1 has
  one — the name that resolves nowhere — and is the node this was written
  for. A name that resolves is one somebody dials, maybe through a port
  forward on a router the node cannot see, and a move would break it.
- **A move needs the peer to have answered over HTTPS within a minute.**
  The collector notes each authority that hands back its errands. Without
  it, an authority switched off for an hour would be met with a move every
  five minutes, each costing the LAN siblings their session, and no census
  to tell them the new port.
- **The crate can only rebuild.** `defguard_wireguard_rs` sends
  `ReplacePeers` with every device write, so a move rebuilds the interface
  and a LAN sibling loses its session for a moment. The dialled one is
  dead already.
- **The side that waits judges by where the packets came from.** It cannot
  see the other side's keepalive, but a learned endpoint off its own
  networks came across the internet, which nobody dials without one. On
  its own LAN it never calls a tunnel stale and never forgets, so the two
  VMs — one network — cannot show the forgetting; a test does.
- **It says so** in `tunnel_repair`, one row per peer: the first redial of
  a dead stretch, every move, every forgetting. A stale tunnel is the
  concern "A tunnel that stopped working" and reads **Lost** on the
  connections page; the never-answered concern gains the same last action;
  `doctor` prints `STALE` and a `repair` line under the path.

### The pass that undid a roam — 2026-12-25, shipped in v0.52.3

node-0's edge answered 502 now and then for a copy on a node behind a
home router, five seconds after asking, and the two cuts that were
timed fell thirty seconds apart. node-0's own journal had them: `this
peer differs … field="endpoint"`, `the repair pass changed the overlay`,
at those two seconds — and at every pass, 1022 times in a day.

That node's name resolves, in public DNS, to `192.168.1.102`. It is
public, so node-0 gives its peer the endpoint the name gives, and the
kernel then learns where the node really calls from, `203.0.113.39:6170`.
`difference` read those two as a difference, and each pass wrote the
first over the second: from then on node-0's packets went to somebody
else's network until that node sent its next one. Most times that was
inside a second. When it was not, the edge gave up.

It is the fault this document already records once, "a private node,
held by its authority as public", met again through a name instead of
an address typed as one — and made thirty seconds long by this phase,
which runs at every pass what used to run at every start. A public name
behind a router that changes the source port would be undone the same
way.

**Where a peer was just heard from is where it is.** WireGuard moves an
endpoint to the source of every packet it authenticates, so an endpoint
the kernel holds for a peer that has sent something lately is a fact,
and the one this node would write is a guess from a name. `Hearing`
keeps, per peer, the pass at which the kernel's count of bytes received
was last seen to grow, and a peer heard from within twenty-eight seconds
— under the loop's thirty, over a keepalive's twenty-five — keeps the
endpoint the kernel has. One whole pass with nothing received, and it is
dialled where its name says.

What that costs, and it is the row of this phase's table that changed:
**an authority whose name moves is followed when the old address stops
answering, not when the name changes.** Between thirty and sixty seconds
after the last packet, where it was one pass. Jorge asked for it to be
well under two minutes, which waiting for a handshake to go stale would
have been. A node that restarts takes each peer at its handshake's word
for one pass, so a start still tells the kernel nothing.

`doctor` names the peer under `knows`: `dialled   NOWHERE`, with the
name and the private address it gives, when no address the name gives is
one the world or this machine's own networks can reach. Printed and not
counted: it is that node's name to mend.

On the VMs, with the authority's name pointed at an address nobody
holds in the member's `/etc/hosts`, and the authority made to speak only
every twenty seconds as a node behind a router does:

| Build | One call a second, member to authority over the overlay |
|---|---|
| before | 3 of 150 unanswered, each just after a pass, two of them thirty seconds apart; `this peer differs` at every pass |
| after | 0 of 180 across six passes, the kernel still at the address it learned |
| after, the authority silenced | dialled where the name says 42 s later |

Not done: nothing stops a node whose name resolves only to a private
address from calling itself public and being offered as an edge.

## One instruction per node, the owner's included — 2026-12-09

Phase 14 below was written about one kind of errand. Read against the
code on 2026-12-09, at Jorge's request, the fault it describes belongs to
no kind: it is what happens wherever a node does a thing for itself by
one path and asks another node for the same thing by a second. Every fact
then has to be taught to both, and the path nobody watches lags. So the
rule is for every kind, and phase 14 is the first place it is applied:

**The owner builds one instruction for each node that does something for
it, itself included, and one function on each node carries it out.** Its
own is a call; another node's travels as an errand. What the node then
does is built from the instruction and from nothing else.

| Kind | What a node does | On the owner today | Two paths |
|---|---|---|---|
| `Host` | Runs copies of a service | `Deployer::deploy`, from its rows | Yes — phase 14 |
| `Database` | Runs a primary or a standby | `deploy` and `prepare_engine`, from its rows | Yes — phase 15 |
| `Store` | Runs a store of buckets | `deploy` and `prepare_store`, from its rows | Yes — phase 15 |
| `Edge` | Answers for a name | `routing::sync`, from its rows; `tell_edges` skips this node | Yes — phase 16 |
| `Zone` | Answers DNS for a zone | Its own rows; `tell_servers` skips this node | The data only: one server reads both |
| `Directory` | Knows where a project runs | Computed from its rows | The data only: one reader, one branch on whose project it is |
| `Certificate` | Holds a certificate for a name | It has it already | Nothing to unify |
| `Manage` | Moves to a release | The install button | The checks, written twice |
| `Command` | Restarts, or backs up, once | The backup button | The checks, written twice |

Four kinds do the same work two ways, and three phases take them in the
order of what they share: plain services, then the engines that start
through the same `deploy`, then names.

**Half of it is already there.** `collect::carry_out` is one door for
every kind, and a node already carries out the errands it queued for
itself by that door (`collect::from_here`). What is missing is each
kind's body being safe to run on the owner, which is the next rule.

**Every body is two halves, and the owner runs only the second.**
*Record* writes what an instruction from another node leaves here: the
rows this node's pages and reports read, and the instruction as it
arrived. *Converge* makes the machine match the instruction. On the owner
the rows are where the instruction came from, so recording it there would
write a poorer copy over the original — phase 14 lists what
`host_service` would do to them. So *record* takes the node that sent the
instruction, and there is no way to hand it this one.

**`Edge` has paid for this as `Host` has.** Who may connect (`allowed`),
a redirect (`redirect_to`) and a store's public half (`s3_public`) each
worked on the owner, from its rows, before the errand learned to carry
them. `ALLOWLISTS_SINCE` is that lesson's version.

**The rest needs no phase.** `Zone` and `Directory` already have one
reader, so each gets a test that what is sent is what the owner itself
uses. `Manage` and `Command` ask their questions in one place instead of
two: the console's use cases (`node_user_install_release`,
`node_user_back_up_now`) and the collector (`be_at_release`, `do_once`)
each check today whether the node is supervised and whether an update or
a backup is already running. `Certificate` is a transfer.

**Where it stands, 2026-12-09.** The three phases are built and each has
run between the two VMs. Of this last paragraph nothing is: the two
tests for `Zone` and `Directory`, and the one place for `Manage`'s and
`Command`'s questions.

## Phase 14: one way to start a copy — proposed 2026-12-05, built 2026-12-09

A copy on this node and a copy on another start by two paths, and every
fact that has to reach a copy has had to be taught to both. The one that
lags is always the far path, because nobody watches it until a copy runs
there: the ceilings did not travel (a far copy ran with no `memory.max`),
the release did not travel (node-l1 ran whatever `:latest` it had first
pulled), and on 2026-12-05 the ports did not travel — a devbox placed on a
private node answered HTTPS through node-0 and nothing on its published
SSH port, because `errand::Host` carried one port, the first with a name,
and the owner forwarded published ports for databases only. Asked for on
2026-11-18, for automatic scheduling, rebalancing and bringing copies back
when a node goes down: all three are "change the placement, say it
again", and that is only one operation if saying it is the same wherever
the copy lands.

### What is true

- **Here**: `Deployer::deploy` asks `room_to_start` (the organisation's
  quota and this node's room), takes the release, and for each of
  `mine()` runs `deploy_one` straight from the owner's rows.
  `published_ports` gives a published port to the portmap plugin as a
  DNAT on every interface, and every named port an overlay port once this
  node is on an overlay.
- **Elsewhere**: `holders()` builds one `errand::Host` per node from the
  same rows; it travels through the queue and the channel; that node's
  `collect::host_service` admits it with its own meters, writes derived
  rows (project, service, ports with no name and nothing published,
  ceilings, process, slots), stops what was not named and queues its own
  `DeployService`, which ends in the same `deploy_one`. The copy's address
  and overlay ports come back in the report; the owner routes names to
  them, and forwards published ports to them (`forwards_wanted`, for
  ordinary services too since the devbox).
- **Managed engines** have errands of their own: `Database` for a standby
  or a primary elsewhere, `Store` for Garage.

So the instruction exists already, and so does its executor. The plan of
2026-12-05 stopped there: what is missing is the owner sending the
instruction to itself. The review found five more things that are true,
and each of them changes the design.

### What the review found, 2026-12-09

1. **Both paths end in one function, and it reads rows that are not the
   same thing on both nodes.** `try_deploy` takes a `Service`. On the
   owner that is the row somebody edited; on another node it is a copy
   `host_service` made from the instruction, so whatever the instruction
   lacks is a default there and nobody is told. Two are missing today:
   `log_timestamps` and `log_budget` are not on `errand::Host`, so a copy
   elsewhere writes no timestamps whatever the switch says and keeps that
   node's own log budget. Read in the code, not seen on a node. Sending
   the owner its own instruction would not have found it: the owner would
   still have read its rows.
2. **The far node's body would rewrite the owner.** `host_service` sets
   the service's image to the digest, replaces its environment, and
   deletes it when it is given no slots. On the owner the first breaks
   matching the next push against the tag the row watches, the second
   copies every group's variables into the service, and the third deletes
   a service whose copies all run elsewhere.
3. **An instruction that arrives is a deployment, and a boot is not.**
   Every `host` errand ends in a `DeployService`, and a deployment removes
   the container and makes it again. Only `would_change`, on the owner,
   keeps a repeated instruction from restarting a copy. `reconcile` starts
   what is not running and replaces what was started with something the
   rows no longer say — its ports, its parent cgroup, a database's
   archiving (`started_as_asked`) — and leaves the rest. So the Deploy
   button restarts the copies here and says nothing to the others unless
   something changed. Seen in wabot-dev's log of 2026-12-02: `no copy
   here: the nodes holding this service were told to run it`, six times
   for `whoami`, whose one copy was on wabot-dev-2 — nothing was sent and
   nothing was deployed there. The line is false as well.
4. **The instruction is built in two places, and placement is changed in
   three.** `Deployer::holders` builds it, and so does `send_there` in
   `set_service_placement_command`, field by field, with a pull token
   minted at every submit. A placement that leaves a copy here says it
   twice: the form queues one, and the deployment the form queues says it
   again in the same words, because the form's carries no subject for
   `would_change` to find. Seen in a test on 2026-12-09: two identical
   `host` errands for one submit, and that node deploys at each. The form
   also decides by where a copy is whether to stop it before moving its
   row, whether dropping it is `forget_replica` or a row removed, and
   whether to queue a deployment or only sync the routes. `drain` decides
   again, and gets one wrong: a copy it brings to this node is not
   started. It moves the row, which clears the address, and tells the
   other nodes; nothing deploys here, and the watch takes a copy with no
   address for a deployment that failed. It comes up at the next
   deployment or boot. Read in the code, not run on a node.
5. **The owner cannot ask itself afterwards.** `host_service` asks for
   room before it writes the ceilings, so what that node held a moment ago
   is still on its rows. On the owner the form has already written them,
   so anything asking at deployment finds a promise that did not grow and
   refuses nothing. The owner's admission is at its forms —
   `set_service_resources_command` asks `room_for_every_copy` before it
   writes, the placement form asks `room_for_one_more` — and only starting
   a stopped service changes a promise inside `deploy`.

### The design

- **One instruction, built in one place.** `errand::Host` is the whole of
  what a node runs for a service, and one function builds it from the
  owner's rows for a node: image by digest, environment, every port
  reached from elsewhere, slots, running, ceilings, process, volumes.
  `holders()`, the placement form, `drain` and the owner's own start call
  it, and `send_there` goes. It gains what a copy is started with and
  never travelled — the log's timestamps and its budget — and when the
  service was last asked to start afresh.
- **A copy is built from the instruction and from nothing else.**
  `try_deploy` stops taking a `Service`. It takes what the instruction
  says, in a value only an instruction makes, beside what is this node's
  own: the project's network, the directories, the names, the
  authorities. A setting added later cannot then reach a copy here
  without being on the instruction, and it is the compiler that says so.
  Until phase 15 a managed engine's is still made from its row, by a
  constructor that phase removes.
- **Two halves.** `collect::host_service` leaves the collector and
  becomes `infra::deploy::hold(instruction, from)`: *record*, then
  *converge*. Record is what `host_service` writes today — the
  credential, the project, the service and its ceilings and process, the
  ports, the volumes and the slots, and the service gone when no slot is
  named — and it keeps the instruction as it arrived. Converge stops the
  copies the instruction does not name, starts the ones missing and
  replaces the ones that differ, writes each one's address and overlay
  ports on its row, and syncs the routes once. The owner calls converge
  and never record.
- **Converge compares.** A container carries a label saying what it was
  started from, as it carries its ports, its parent and its archiving
  today, and one that already matches is left alone. That is what lets an
  instruction be said twice, and a boot go through the same function
  without restarting the node's containers. Starting afresh is then
  desired state too, which is the trick phase 11 used for a release: the
  instruction says since when, and a copy started before that is
  replaced. What the instruction does not name is asked of containerd,
  by the service's containers, never of the rows: on the owner a copy
  that moved has a row that already says elsewhere, which is why the form
  stops it before it moves the row.
- **Delivered in-process to itself.** The owner's own instruction is a
  call, not an errand: no queue, no channel, no envelope. A single-node
  install needs no network machinery, and a refusal lands on the
  service's row inside the deployment the button queued, as it does
  today. Every other node gets the same value through the queue.
- **Placement is one call.** Whatever changes where copies run — the
  form, `drain`, the planner — writes the rows and makes one call, which
  queues this node's deployment and tells every node that holds a copy or
  has just lost its last one. The form's own stop, its two ways of
  dropping a copy and its branch for "nothing here" go.
- **Admission asked once per question, before the rows change.** *Does
  the organisation have room?* is the owner's, for the whole service —
  `quotas::admits`, kept where it is. *Does this machine have room?* is
  one function that takes the instruction a node would be left with:
  exact for this node, from its meters, and a forecast for another, from
  what it last reported. Whatever is about to change the rows asks it
  first, for every node the change touches, and another node asks it
  again when the instruction arrives, with its own meters. Inside a
  deployment on the owner it is asked only where the deployment itself
  changes the promise: starting a stopped service. This is also the
  placement form asking about what the whole submit leaves on each node
  rather than "one more" per move.
- **Reached the same way.** A copy's row says how it is reached per
  container port: its bridge address on its own node, its overlay port
  from elsewhere. Routes and published ports read that and nothing else;
  "here or elsewhere" is a property of the row, not a branch in the
  caller.
- **Reconciled the same way.** At boot and in the watch a node converges
  on what it holds: its own instruction, built from its rows, and each
  one it kept for another node. A boot where everything runs restarts
  nothing, as today.
- **The wire gains fields and loses none.** A node older than this reads
  past them: it writes no timestamps, as today, and deploys at every
  instruction that arrives, as today, so `would_change` stays for it. For
  a node that compares, saying it again costs nothing.

### Decisions

Jorge said to implement on 2026-12-09, with each of these as proposed.

1. **A published port of a copy here: DNAT or forward.** One mechanism for
   both would be the forward this process already holds for copies
   elsewhere. It costs the client's address — the container sees the
   node's — and a copy in user space per byte. The allowlist is not lost
   either way: `WABOT-ALLOW` is in `mangle PREROUTING`, ahead of both.
   Decided: keep the DNAT for a copy here, chosen in the one function
   that decides every published port's target. The condition stays, but
   in the data plane, at one place, where it buys something.
2. **What a far node keeps.** Derived rows, the last instruction as it
   arrived, or both. Proposed on 2026-12-05: derived rows. Decided:
   both. The rows are what its console and its reports read. The
   instruction, kept as the JSON that arrived, is what converge reads at
   a boot with the owner away, and a node that has just been updated
   finds in it the fields its older version read past — node-l1 took the
   0.47.3 instruction on 0.47.2 and bound no port until the next
   deployment. A copy held from before this phase has none kept: one is
   made from its rows the first time it is needed, by the only function
   that reads a held service that way, and replaced when the owner next
   speaks.
3. **Managed engines in this phase or after.** Decided on 2026-12-09:
   after, as phase 15. So `mine()` and the "no copy here" branch go for a
   plain service and stay for an engine until then.
4. **Deploy with nothing changed.** Today it restarts the copies here and
   leaves the others. Decided: every copy, wherever it runs — a button
   that restarts part of a service is what nobody means.

### What it does not do

- It does not schedule. Placement stays a person's or the planner's; this
  makes moving a copy one call, which is what the planner needs.
- It does not decide that a node is down. Bringing copies back needs
  that, and a rule for a node that returns still holding a slot the owner
  has given away; neither is here.
- It does not move a volume. A copy that keeps one stays where it is.

### Steps

1. Move `collect::host_service`'s body to `infra::deploy::hold`, as
   record and converge; the collector calls it. No behaviour changes, and
   the existing tests move with it.
2. One builder for the instruction, used by `holders()` and the placement
   form. `send_there` goes, and a placement is said once.
3. The instruction carries the log settings and since when the service
   starts afresh; a node keeps what arrives (decision 2).
4. `try_deploy` takes what the instruction says. The label, and converge
   comparing against it.
5. `Deployer::deploy` builds its own instruction for a plain service and
   converges in-process.
6. One call for a change of placement, used by the form, `drain` and the
   planner.
7. One admission function taking an instruction, asked by the forms
   before they write and by record.
8. One function for every published port's target (decision 1), feeding
   both the portmap plugin and `forwards`.
9. `reconcile` and the watch through converge.

### How it will be known to work

- `try_deploy` has no `Service` to read. That is the compiler's.
- An instruction from this node to itself changes no row. Every table is
  read before and after, found by asking the database which there are,
  for a service running, stopped, and with no copy here.
- The rows a node writes from an instruction give the same instruction
  back, with every field set to something other than its default.
- One submit of the placement form queues one instruction per node. The
  probe of 2026-12-09, kept.
- Whether a copy is left, replaced or started is a decision on values,
  tested like `restarts::decide`, because a test cannot reach containerd.
- On the VM, with the pid of every container read before and after: a
  restart of the node changes none; the update to the release that
  carries this changes none, which its notes say either way; a drain that
  brings a copy home starts it; Deploy restarts the copy on the other VM.
- On the VM: a node updated across this phase and restarted with its
  owner away starts its copies.
- The devbox: published SSH and a named HTTPS port, one copy on node-0
  and one on node-l1, both reached on their published ports from outside.
- The VM walk: a single node with no network configured deploys, stops
  and restarts exactly as before.

### What was built, 2026-12-09

Steps 1 to 7 and 9 first. Step 8 was left that morning — `published_ports`
and `forwards_wanted` already decided between them that a copy here is a
DNAT and a copy elsewhere a forward, and folding them into one function
risked changing what is written on a container's ports label, which is
what a boot compares — and built that afternoon, when Jorge asked for it
with phases 15 and 16.

- **`infra::deploy::publish::targets`** is step 8: the one function for
  every published port. For each it answers the copies here the kernel
  rewrites it to, or the address this process carries it to, and never
  both. `published_ports` and `forwards_wanted` read it, where each
  decided its own half. The label did not change: a test writes it for a
  service with a published port and a named one and was run on the code
  before and after, so the release recreates no container for this.

- **`Deployer::said`** is the one builder. `holders()` adds the slots and
  the credential per node; `instruction_here` is what this node starts
  from: `said` for a service of its own, the kept instruction for one it
  holds. `send_there` is gone.
- **`infra::deploy::instruction`**: `instructed(row, said)` is the
  `Service` a copy is started from — who it is from the row, everything
  else from what was said, in a literal with no `..row`, so a field added
  to `Service` does not compile until somebody says which it is. The
  environment and the volumes are read off the instruction too. So this
  is not the separate value the design asked for: `try_deploy` still
  takes a `Service`, and the guarantee is in how that one is made. The
  ports are still read from rows, which is step 8's.
- **`infra::deploy::hold`**: `record`, then `converge`, reached only from
  the collector. It keeps what arrived in `service.held` (migration
  0088), without the credential.
- **The label is `wabot.instruction`**, a digest of the instruction as
  this version reads it, less what starts no container
  (`STARTS_NOTHING`). `deploy` leaves a copy that is running, labelled and
  as said; a boot leaves one with no label and replaces one whose label
  says otherwise. Managed engines are deployed as before.
- **Starting afresh** is `Host::afresh_since`, from `service.afresh_at`,
  written by the deployment the Deploy button queues
  (`DeployService::afresh`). The page offers that button only while a
  service is not running, so what this changed in practice is everything
  else that deploys with nothing new to say — a settings form saved
  unchanged, a release already running, a placement — which now restarts
  nothing, here or elsewhere.
- **`Deployer::placed`** is the one call for a change of placement, from
  the form and from `drain`. The form still stops a copy before it moves
  its row, and still drops one by where it ran: what the instruction does
  not name is asked of the rows, not yet of containerd.
- **`Deployer::room_on`** is the one question about a machine's room. The
  ceiling form, the receiving node and the placement form ask it; the
  form asks once per node, for what the whole submit leaves there
  (`left_holding_more`), this node included. A new service's first copy
  still asks `room_for_one_more`, which is what it is.
- **`holders()` queues inside the write that reads the last instruction.**
  A placement and the deployment it queued could each find nothing said
  and both say it; found by a test that failed one run in a few.
- **The log's timestamps and budget travel** (`LOG_SETTINGS_SINCE`), and
  the form names a holder too old to read them.

### What the VMs said

wabot-dev as owner and wabot-dev-2 as holder, with the pid of every
container read before and after each step:

- The owner's first start on this code restarted nothing, there or on a
  holder still on 0.46.3.
- With the holder on 0.46.3: Deploy restarted its copy; a copy added on
  the owner started and left the holder's alone; the same placement
  submitted again restarted nothing; a drain brought the holder's copy
  home and it was running here in seconds; moving it back was one
  deployment there.
- The holder updated from 0.46.3: nothing restarted.
- With both on this code: Deploy replaced the holder's unlabelled copy
  and labelled it; an instruction that changed only the disk reservation
  arrived, was written on the holder's row, and left the copy with the
  same pid; timestamps turned on at the owner were on the holder's lines
  after the next Deploy; a restart of the holder restarted nothing; a
  copy killed there was started again by the watch, with the same label
  and its timestamps.

- The owner at 144 MB promised of 210: two more copies of 64 MB here
  were refused by this node's own meters, one was admitted and started.
  Adding copies here used to be asked of nobody.
- `scripts/vm.sh suite`: 1875 passed as root, and nothing on the machine
  changed.
- Step 8, the same day: a database published on the owner with its
  primary on the other VM was answered on the owner's port by this
  process and reached the primary; one with its primary here was the
  kernel's, with no listener; both stayed closed until their list named
  the caller. Neither VM recreated a container when it took the build.

Not yet: any of it on node-0 and node-l1, where the instruction crosses
a real network, nor the devbox.

## Phase 15: engines through the same door — designed and built 2026-12-09

`Database` and `Store` are placed by errands of their own
(`standbys::dispatch`, `stores::dispatch`) and were held by
`collect::hold_database` and `collect::hold_store`, which wrote an
engine's rows and ended, as `host_service` did, in a `DeployService`. On
the owner `try_deploy` read the same things off its own rows through
`prepare_engine` and `prepare_store`. Asked for by Jorge on 2026-12-09,
with step 8 and phase 16.

### What reading the code found

The same fault phase 14 describes, in the five places an engine's
instruction is poorer than a plain service's:

1. **A database's CPU ceiling never travelled.** `errand::Database` and
   `errand::Store` carry memory and no CPU, and the row a holder makes is
   born with half a core. The resources form sets both for an engine, so
   a database given two cores ran with two on its owner and half of one
   on every other node. Seen on the VMs: `cpu.max` read `50000 100000`
   there whatever the owner said.
2. **Nor how its log is kept**, for either engine, nor a database's disk
   reservation. The log form is offered for an engine and its page said
   nothing about the copies it did not reach.
3. **Deploy reached no copy elsewhere, and the log said it had.** With no
   copy here `deploy` said the same instruction again, which
   `queue_if_changed` drops: `no copy here: the nodes holding this service
   were told to run it`, for a database nothing was sent to.
4. **Every instruction that arrived was a restart, and so was every
   deployment on the owner.** A database has no way to be told the same
   thing twice: saving a form with nothing changed restarted the primary
   here, and anything that made the payload differ restarted it
   elsewhere.
5. **Nobody asked the receiving node whether it had room.** A plain copy
   is admitted by the holder's own meters when its instruction arrives; a
   database or a store was written straight through.

### The design

What an engine's instruction carries that a plain copy's does not, and
what each turned out to need:

- **A role per slot.** Already there: the instruction names the slots
  and which is the primary's, and a copy's role is whether its slot is
  that one. Nothing to add, and the reason a database's slots are part of
  what a copy is compared on (below).
- **Where the primary answers**, which exists only once it has deployed.
  The order stays as it was: the node holding the primary is told at
  once, a node holding only standbys is told nothing until the primary's
  port is known, and `primary_reported` says it again when the port
  arrives. This node's own instruction is built either way, and a standby
  here with nowhere to follow is refused by the deployment in the words it
  always used.
- **Credentials and a certificate that are the owner's.** The credentials
  are in the instruction. The certificate stays its own errand, because a
  renewal is a signal and not a restart.
- **A seed or a restore before the first start.** Not in the instruction:
  a restore is something the node holding the primary did to it, and a
  backup is that node's. It is the one thing an engine's row keeps that no
  instruction says, beside who the row belongs to.
- **For a store, its buckets and its keys.** In the instruction, and put
  into the running Garage rather than into a new container.

And the design is phase 14's:

- **One builder, and this node gets one too.** `standbys::said_here` and
  `stores::said_here` build this node's instruction with the function
  that builds every other node's. Who may follow the primary is worked
  out once, for whichever node holds it: the owner used to work its own
  out from its rows and send the other node's.
- **A copy is started from the instruction.** `instruction::Said` is what
  a node starts a service's copies from, for all three kinds. The
  `Service` comes from it — ceilings and log settings included — and so
  do the engine's row (`instruction::engine`) and the store's
  (`instruction::store`), each written out with no `..row`. A node
  holding a copy writes that same value as its row
  (`databases::adopt`), so its row cannot say what the instruction did
  not.
- **Two halves.** `hold::database` and `hold::store` are *record*, then
  *converge*, as `hold::hold` is for a plain service, and the collector
  only calls them. Record keeps the instruction as it arrived, and asks
  this machine whether it has room before it writes the ceilings.
- **Converge compares.** A database's and a store's container carries
  `wabot.instruction` too. What starts no container differs by kind: a
  database is replaced when its slots change, because a primary admits
  the standbys beside it by a file it reads at its start; a store is not
  replaced for its buckets and keys. A store's container from before the
  label is judged as it always was, by what its rows said before the
  instruction, so the release that brings the label restarts no store to
  add a bucket.
- **Starting afresh** is `afresh_since` here too, so Deploy reaches every
  copy.

### What it does not do

- It does not put a store's buckets and keys through the instruction on
  the owner: a form there writes the rows and puts them into the running
  Garage, and the node holding a store elsewhere writes its rows from the
  instruction and does the same. What a node keeps gives the instruction
  back, by a test.
- It does not move a primary, promote a standby or carry a backup. Each
  is what it was.
- An engine's volume and its port are still rows, written by whoever made
  the row, from the engine's kind.

### What was built

- **The instruction carries** `cpu_millicores`, `disk_limit` (a
  database's; a store's already travelled), `log_timestamps`,
  `log_budget` and `afresh_since`, for both engines. A holder writes a
  CPU ceiling only when one is said: an owner older than this says none,
  and clearing the half core the row was born with would leave the copy
  the node's whole share.
- **`instruction::Said`**, its three digests and the three lists of what
  starts nothing; `Deployer::instruction_here` answers for every kind,
  from the kept instruction on a holder and from the builder on the
  owner. A copy held since before instructions were kept is built from
  its rows by the same builder, which reads there what the last
  instruction left.
- **`hold::database`, `hold::store`**, with the room question
  (`Deployer::room_on`) asked of this machine for both.
- **`standbys::followers`** answers for a primary here as for one
  elsewhere, and the file Postgres reads comes out the same as it did
  from the rows: a test compares the two.

### What a release carrying it has to say

- **A database's copy on another node restarts once when its owner is
  updated.** The instruction gains fields, so it is said again; a holder
  on an older version deploys at every instruction that arrives, and one
  on this version replaces a container that says nothing about what it
  was started from. A store's does not restart.
- A database on its own node is left by the update and replaced by its
  first deployment after it, once, as every deployment used to do.
- After that a form saved unchanged restarts no database, and Deploy
  restarts every copy of one.

### What the VMs said

wabot-dev as owner, with one database whose primary is on wabot-dev-2 and
one whose primary is here, and the pid of every container read before and
after each step:

- The owner updated first: nothing restarted there, and the other VM —
  still on the build before this — was told once and restarted its copy
  once. The holder's own update restarted nothing.
- The far database: its resources form saved unchanged restarted
  nothing; the CPU ceiling raised to one core arrived, and `cpu.max`
  there read `100000 100000`; the same form again restarted nothing; a
  disk reservation alone arrived, was written on the holder's row and
  left the copy; timestamps turned on were on its lines; Deploy restarted
  it; a restart of either node restarted nothing; the copy killed was
  started again by the watch from what was kept, with the same label and
  its ceiling.
- The database here: its first deployment after the update replaced it
  once; the same form again restarted nothing; a ceiling changed and
  Deploy each replaced it.

Not seen: a store between the two VMs, which 512 MB does not leave room
for beside two databases; the holder's own refusal for want of room,
because the owner's forecast refuses first; a standby on a third node.

## Phase 16: one way to answer for a name — designed and built 2026-12-09

`tell_edges` built an `errand::Edge` for every node chosen to serve a
name and skipped this one. This node's own routes came from
`routing::sync`, out of ports, redirects and public buckets; a name served
for another node came from what `collect::serve_name` wrote. Two writers
of one table, and the three fields that were late to the errand are the
price.

### What reading the code found

1. **A database's name was proxied by every node but its owner.**
   `routing::sync` skips a database — an edge speaks HTTP, and a request
   forwarded to 5432 arrives as a startup packet — and `tell_edges` did
   not: a database's name pointing at another node was sent there like
   any name, and that node proxied HTTP to the database's port.
2. **A redirect was sent with another port's copies.** This node routes a
   redirect by the port it points at. The errand looked the name up among
   the ports, found none, and took the service's first named port: with
   two named ports, a redirect to the second was withdrawn from an edge
   whenever only the second had a copy answering.
3. **Who may connect was read two ways**: off the service's rows here,
   off the route elsewhere.

### The design

- **One builder.** `names::said` answers, for one service, every node
  chosen for one of its names and the whole of what that node is told —
  this node among them. `tell_edges` queues the others'; `routing::sync`
  makes this node's routes from its own.
- **Reached the same way.** `upstreams::reached` takes who is going to
  dial: a copy on the reader's own bridge is reached at the container's
  address, any other at the overlay port its node bound. It replaces
  `routing::upstreams_of` and `upstreams::upstreams`, which were that one
  rule written for each reader, and it is the only thing in an
  instruction that differs by who reads it.
- **One reading.** `names::answer` turns an instruction into a route, a
  name held with none, or a withdrawal, on the node that built it and on
  every other.
- **Two halves.** `names::hold` is *record* — the claim, the other nodes
  answering for the name, the relay secret, and the instruction as it
  arrived (`claim.said`, migration 0089) — then *converge*. A boot
  converges every name held for another node on what was kept
  (`names::converge_kept`), so a node that has just been updated makes
  its routes from the fields its older version read past. A redirect
  sent to a node too old to read it stayed a proxy after that node's
  update, because the owner says a thing only when it changes.
- **A route of this node's own carries its list**, as one written for
  another node does (`routes::upsert_own`), and the edge reads it there.
  Every form that changes a list already rebuilt the routes; the pass
  that watches the lists for a change made outside the console rebuilds
  them too, where it used to reload the table.
- **`Edge::unrouted`** says a name is held and nothing is proxied for it:
  a database's. The claim stays, because it is what lets a node answer
  the challenge for the certificate the owner orders. A node older than
  this proxies as before.

### What it does not do

- It does not choose which nodes answer for a name, order a certificate
  or relay a challenge. Each is what it was.
- A name on no port and on no redirect reaches nothing. An edge used to
  be given the service's first named port for it, and this node never
  routed it.

### What the VMs said

- The owner's own name, on a route that now carries its list: 403 from
  an address off the list, 200 once the list named it, within seconds of
  the form.
- A name owned by the private VM and answered by the public one, with
  the public one granting `edge` for the walk: claimed, kept and routed
  there; a redirect answered 301; the public VM restarted and both
  routes were there; the service deleted on its owner, and the claim and
  both routes went.
- **And a fault this found, older than the phase.** With a list on that
  name, the public VM answered 404: the name had been withdrawn from it.
  A report says what the reporter runs and nothing said the other way, so
  a member never knew its authority's version and every question about
  that node's age was answered "too old" — here, "an edge that would
  ignore the list is not given the name". On a network where a private
  node owns the services and a public one answers for them, which is what
  node-l1 and node-0 are, no name with a list was served at all. The
  answer to a report says what the answering node runs now
  (`api::Heard::version`), and the same walk then read 403 off the list
  and 200 on it. An authority older than this still says nothing.

- `scripts/vm.sh suite`, with step 8 and both phases in: 1907 passed as
  root, and nothing on the machine changed.

Not seen: a name answered by two nodes at once, a store's public half on
another node, any of it across a real network.
