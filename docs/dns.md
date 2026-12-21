# The nodes as name servers

## What it is for

On 2026-10-19 teresaasprilla.com went dark without anything on the node
changing. Its zone lived in Linode's DNS Manager, Linode stops serving a
zone once the account has no machine, and the last machine had just been
deleted. The registrar went on delegating to `ns1–5.linode.com`, and all
five answered REFUSED. The site was up the whole time and nobody could
find it.

So a domain should be able to depend on nothing but the nodes: **the nodes
answer DNS for the zones they are given**, and the operator — or an
organisation, for its own domains — writes the records in the console.

## What was decided, with Jorge

- **The nodes are authoritative name servers.** Not a client for somebody
  else's DNS API: that is the dependency that failed.
- **It is a capability, `dns`, and it starts off.** Every other capability
  reads as on until somebody turns it off, because nodes existed before the
  switches. This one opens port 53 to the internet, so turning it on is the
  deliberate act — and a node can grant it to another, which then uses it
  as a name server, like `edge` for names.
- **A zone chooses which nodes answer for it**, one or several, from the
  nodes that offer `dns`. Administered where it was created, carried to the
  others whole, read-only and evictable there — the shape services have.
- **The name servers are the nodes' own names** (`node-0.network…`), so the
  registrar needs no glue records. The cost: resolving the domain also
  depends on those names' DNS.
- **A zone is a project's** (phase 6), managed by that project's people
  the way its services are. An organisation's are answered by every node
  that offers `dns`, and its people are told which name servers to set at
  their registrar; they do not choose nodes.
- **First version:** zones, records, choosing nodes, organisations, and a
  check that says whether the registrar really points here. Records made
  for services by themselves, importing a zone file and wildcard
  certificates come later.

## Phase 1: this node answers for its own zones

- **`hickory-server` 0.26**, authoritative half only: no resolver, no
  DNSSEC, no TLS — nothing that brings a C toolchain into the build. A
  catalog of in-memory zones, built from the rows and swapped whole on every
  change (`infra::dns::Zones`), like the route table.
- **SOA and NS are written by the node**, never typed: NS from the zone's
  servers, the SOA's primary is the first of them, the serial is
  `zone_serial::next` — the clock, or one more than before.
- **REFUSED outside its zones, no recursion, no AXFR.** An open resolver is
  an amplifier anybody can aim. `ANY` is answered minimally by hickory.
- **A share per source over UDP**: twenty a second, bursts of forty. A
  spoofed source is the whole of an amplification attack and only UDP can be
  spoofed; a real resolver that is cut off retries over TCP.
- **It binds the addresses the node holds, never `0.0.0.0`.** On Debian
  `systemd-resolved` holds `127.0.0.53:53` and `127.0.0.54:53`, measured on
  node-0. `[dns] listen` overrides, `[dns] port` (or
  `WABOT_DEPLOY_DNS_PORT`) moves it for a development node.
- **Port 53 is open only while it is needed**: the node provides `dns` and
  answers for at least one zone. The listener follows both without a
  restart — the `dns` switch and every zone change wake it.
- **A zone is addressed by its domain** in the console: `/dns/example.com`.
  The name is unique on a node, and an id in the breadcrumb is nobody's
  name.
- **TXT is cut into 255-byte strings** rather than refused, because a DKIM
  key is longer than one, and quotes pasted from a provider are dropped.
  CAA is `issue` and `issuewild`; `iodef` is refused.
- **Invariants beside the `INSERT`**: one zone per domain on a node; a
  CNAME stands alone at its name; no CNAME at the apex; an owner cannot
  reach into another owner's zone; an organisation cannot take the node's
  own name or another organisation's console domain.
- **`doctor` asks the thing**: a SOA query to each address the listener
  binds, and the serial it hears back.

### What the VM said

Measured on the Alpine VM node, with the console driven with scripting off:

- Off by default, and nothing on port 53 until a zone exists — then
  `192.168.5.15:53` over UDP and TCP, and still nothing on loopback.
- `aa` on every answer for the zone, no `ra`; NXDOMAIN carries the SOA;
  `google.com` is REFUSED.
- A 476-character DKIM key: truncated over plain UDP, whole over TCP.
- Turning `dns` off closed the port and turning it on opened it again, in
  the same process.
- A pasted `"v=spf1 include:mailgun.org ~all"` lost its quotes, and a
  record typed as `k1._domainkey.mg.teresaasprilla.com` was stored as
  `k1._domainkey.mg`.

## Phase 2: the zone travels to the nodes chosen for it

- **`errand::Kind::Zone` carries the whole zone**, every time: records,
  serial, and the name servers **by name**, because the other nodes that
  answer for it may be machines the receiver has never heard of. A
  separate `withdrawn` rather than an empty list, because a zone with no
  records is still a zone.
- **`dispatch::tell_servers` is `tell_edges` again**: rebuilt from the
  rows, `queue_if_changed` on `zone:{id}`, never to this node, never to a
  node outside `candidates_for(Dns)`, and a withdrawal to every node taken
  off. Sent after every change and once at boot.
- **On the receiving node, `serve_zone` claims the domain**: refused when
  that node has its own zone for it or holds it for somebody else. The
  copy is read-only there and evictable — and evicting is one-way, the
  owner sends it again on its next change unless the grant goes.
- **A withdrawal needs no permission**, the rule edges learned: revoking a
  grant must not block the message that cleans up after it.
- **Revoking `dns` takes the zone off the air at once.** What a node
  serves is computed asking the grant every time, the listener refreshes
  it every minute, and the rows go at boot (`forget_ungranted`), beside
  `release_ungranted`.
- **The name servers are only the nodes that answer**: this one and the
  peers still granting `dns`. A chosen node that withdrew is neither sent
  the zone nor listed in its NS — resolvers sent there would hear nothing.
- **The zone's page offers the nodes that agreed**, a disabled box for one
  that did not, and what each was last sent: waiting to be collected,
  answering, told to stop, or the refusal and its reason. The POST checks
  again; a box is a courtesy.
- The token minting form no longer asks for `dns` by default.

Verified on the VM node only as far as one node goes — the servers card,
saving it, no errand to itself, the minting form. **Two nodes answering
for one zone needs two public nodes on one network**. The two VMs can
join each other since 2026-11-20, so it can be walked there; it has not
been yet.

## Phase 3: organisations add their own domains

- **The same bodies, two doors.** Creating a zone, adding and removing a
  record, deleting one and describing one are commands now — `CreateZone`,
  `AddRecord`, `RemoveRecord`, `DeleteZone`, `DescribeZone` — reached by a
  `node_user_` and a `tenant_user_` use case each, the moment a second
  actor needed them.
- **An organisation chooses no servers.** Its domain is answered by this
  node and every other that offers `dns` to it, and its console says which
  name servers to set before a domain is even added. Choosing is the
  operator's, on the same zone, from the machine's console.
- **One organisation cannot learn another's domains.** A zone that is not
  theirs reads as one that does not exist — same sentence, whoever holds
  it — and the overlap rules beside the `INSERT` (phase 1) keep one from
  claiming inside another's, or the node's own name.
- **Two routers, as for people.** `tenant_dns_*` controllers on
  `tenant_routes`; the operator's door for choosing servers is not
  registered there at all, so it is a 404 rather than a refusal somebody
  has to remember.
- The DNS item in the topbar follows `scope_admin`: the operator, and an
  organisation's administrator.

On the VM node: an organisation created with its own domain, its owner
joined through the link, added `acme.example` and a record, and `dig`
answered it; `teresaasprilla.com` and `wabot.test` were refused with their
sentences; the operator's list showed the zone as Acme's.

## Phase 4: whether the world asks these nodes at all

- **Asked of the parent, without recursion.** A resolver remembers, and one
  whose delegation is broken says SERVFAIL and nothing about why. The
  parent zone's own servers say exactly what the registrar wrote.
- **The parent is found by its NS records, not its SOA.** Every zone cut
  has NS records; not every resolver answers a SOA question. The one Lima
  gives a VM answers `com SOA` with an empty NOERROR and `com NS`
  correctly, and the first version said "no zone above
  teresaasprilla.com answered" for that reason. Measured on the VM node.
- **The resolvers are the machine's own**, from `/etc/resolv.conf`, with
  two public ones only when the file names none. The network sits behind
  a trait, so the walk is tested with answers written down.
- **Kept as facts, said in the reader's language**: the status, the
  parent's list, or the reason there is none — five states, *delegated
  here*, *partly*, *points elsewhere*, *not registered*, *not known*.
- **A minute after starting, then every half hour**, for the zones
  administered here; a button asks now. `doctor` prints the last answer
  and counts anything but *delegated here* or *not known* as a problem.

Against the real internet, from the VM node: teresaasprilla.com read
*points elsewhere — ns1, ns2, ns3, ns4.linode.com*, which is exactly the
`.com` referral that day, and the sentence that would have saved an
afternoon. `acme.example` read *not known*, because `.example` does not
exist.

## Phase 5: a node answers under names of its own

Asked for by Jorge on 2026-10-20, the day after 0.26.0: the registrar for
teresaasprilla.com asks for two name servers, the network has one public
node, and the stopgap typed there was `node-0.network.nubebasura.lat` beside
`ns2.linode.com` — which answers REFUSED for it, so every resolver that
picked it had to try again.

- **The names are the node's, set on the node.** Its operator types them on
  the DNS page — `ns0.nubebasura.lat`, `ns1.nubebasura.lat` — and empty is
  its domain, as before. They are the node's own fact like its addresses,
  so they travel the way `lan` does: on the report to the authority
  (`Report::name_servers`) and in the roster to the members
  (`Member::name_servers`), into a `node.name_servers` column outside
  `save` (migration 0062). A zone administered anywhere lists that node
  under them, and the NS it serves agrees with the NS it is sent.
- **`None` is an older node and changes nothing**, and it is listed under
  its endpoint as it was. Only a change of names is news: it reloads the
  zone table and sends every zone administered here again, and a report
  saying the same names every fifteen seconds sends nothing.
- **What arrives is parsed before it is kept.** A name the listener cannot
  write would take the whole zone off the air with it.
- **The page says where each name leads**: here, elsewhere, or nowhere yet.
  "Here" is an address the machine holds *or* one its domain resolves to —
  behind a provider's NAT the public address is on no interface. `doctor`
  prints the same and counts anything but "here" as a problem.
- **The delegation verdict is worked out when it is read**, from the
  parent's list kept as a fact. Stored, it would have said "points
  elsewhere" about a registrar just set to the new names until the next
  check half an hour later — and it already went stale that way when a
  peer withdrew `dns`.

On the VM node, with scripting off: three names saved as typed, mixed case,
a trailing dot and a comma among them; `dig` answered the three NS at once
and the SOA named the first; the zone page, the organisation's console and
`doctor` all listed them; a name in `/etc/hosts` pointing at a documentation
address read *points elsewhere*; a wildcard and an underscore were refused
with their sentences; clearing the field went back to `node.wabot.test`.

Two names on one machine satisfy a registrar that asks for two and are
still one machine. The form says so.

## Phase 6: a zone is a project's

Asked for by Jorge on 2026-10-20, the day 0.27.0 shipped: a zone belonged
to an owner — the operator, or an organisation — and only that owner's
administrator could touch it. A domain is part of what a project *is*, and
the people deploying its services are the ones who know which records it
needs.

- **A zone belongs to a project, like a service.** A deployer adds and
  deletes zones and records; a viewer reads them. It lives at
  `/projects/<slug>/zones/<domain>`, under DNS in the project's sidebar, on
  both consoles — one controller each for pages and forms, choosing the
  actor's use case by the console the request arrived at.
- **A name has one owner, and the owner is a project.** The overlap rule
  beside the `INSERT` compared owners; it compares projects now. Two
  projects of one organisation, or two of the operator's, are two sets of
  people, and a zone nested in another's would answer for names the other's
  people wrote.
- **Deleting a project tells every node answering for its zones to stop.**
  `ON DELETE CASCADE` takes the rows and nothing else: the peers would have
  gone on answering with nobody left to withdraw them, so `DeleteProject`
  deletes each zone the way the zone's own page does before the project.
- **Who answers is still the machine's choice.** The operator's projects
  start with this node and the operator adds the rest on the zone's page;
  an organisation's start with every node that offers `dns`. The door that
  saves the choice is registered on the machine's console only, so on an
  organisation's it is a 404.
- **`/dns` is gone, from both consoles.** What it held that was the node's
  and not a project's — whether it answers, and the names it answers as —
  is the DNS tab of Settings › Node, beside the switch on Capabilities. The
  tab also lists the zones no project here holds: those another node sent,
  and any the move left without a project. The operator can put those down
  and do nothing else with them.
- **The move is migration 0063.** Each zone administered here went into the
  oldest project of the owner it had, never a project sent from elsewhere;
  one whose owner had no project stayed in none. `tenant_id` is dropped:
  whose a zone is follows from its project, and a second column saying it
  is one that can disagree.
- **A project sent from another node makes its zones there.** Refused beside
  the `INSERT`.

On the VM node, with scripting off: the move put `teresaasprilla.com` and
its six records in `shop`, the oldest of the node's projects, and left
`acme.example` in no project because Acme had none — both still answered.
A zone added from a project's page answered `dig` at once; a record was
added and removed, the delegation checked, and the zone deleted, after
which the node answered REFUSED for it. `blog.teresaasprilla.com` from
another project was refused. As Acme's owner: DNS in the project's sidebar
and not in the topbar, a zone made with no choice of servers, and deleting
the project took the zone off the air.

**A zone left in no project still holds its name.** Nothing can add it, or
a name under it, to a project until the operator deletes it from the DNS
tab — which is what Acme would have to ask for on the VM before adding
`acme.example` to a project of its own.

## Phase 7: a wildcard certificate for a service

Asked for by Jorge on 2026-11-11, with the zones in place: a service's HTTPS
name may be `*.apps.example.com`.

- **The zone is asked for only when Let's Encrypt is.** `AddServicePort`
  takes a leading `*.` over a real name (`Hostname::wildcard_base`). When
  the certificate will come from the authority, it asks `zones::holding`
  for a zone of the service's own project that holds the base, because
  DNS-01 is proved by writing in that zone. Signed here or read from files,
  no zone is needed — nothing is proved. Every other form still refuses a
  wildcard.
- **A name under the wildcard can still be a service of its own**, from
  any project: the exact route and the exact certificate win. Decided by
  Jorge on 2026-11-12.
- **Reaching this node is probed with a random label** under the base, so
  the zone needs a `*` record pointing at the node — the same trick
  `wildcard_works` plays.
- **The certificate is `*.base` alone, over DNS-01.** `acme::ensure` hands
  wildcard names to `ensure_wildcard`. The challenge is a TXT record the
  node writes into the zone (`zones::put_challenge`, marked in
  `dns_record.acme_challenge`, migration 0066), so the listener and the
  zone errand carry it with no knowledge of it. It is removed after the
  order, success or not, and `sweep_challenges` removes what an interrupted
  one left, at boot, without touching a person's `_acme-challenge`.
- **Only the node that holds the zone orders, and it orders whether or
  not it answers for the name** (`wildcards_proved_here`): the edges cannot
  prove a zone they do not hold, so a `*` record pointing only at another
  node would otherwise leave the name with no certificate and no reason.
- **Nothing is spent on a coin toss.** It refuses, with a sentence, when
  this node is not among the zone's servers, and when the registrar's list
  read against the names that answer now (`Delegation::against`) is not
  all of them: `Elsewhere`, `Unregistered`, and `Partly` too, naming the
  foreign server, because the authority could ask it. Unknown goes ahead —
  the authority asks the name itself.
- **The challenge has to be heard before the authority looks.** This node
  reloads its own table at once; every other server is asked for the TXT
  at each address its names resolve to, every five seconds, for up to two
  minutes (`dns::holds_text`). One that has not heard by then abandons the
  order before `set_ready`, which spends nothing, and the reason names the
  server and what it answered. A name server whose name does not resolve
  is refused before an order exists.
- **A CNAME at `_acme-challenge.<base>` is refused** beside the `INSERT`:
  a CNAME stands alone, and a TXT beside one is a record no resolver
  should be handed — the usual sign that the challenge is delegated
  elsewhere on purpose.
- **The edges are sent the certificate and its key.** `Kind::Certificate`,
  consent `edge`, subject `certificate:<name>`. Sent when it is issued and
  right after each edge errand for the name (`Deployer::tell_edges`: a
  deployment, a placement, a boot), so a new edge has it as soon as it
  is told to serve the name — and never from the renewal timer, because an
  errand to an authority is queued again on every call and the timer left
  a copy of the key in a row twice a day. Only a certificate this node
  ordered is sent. A receiver keeps it only from the node that
  holds the claim on the name (`claimed_by`), and only when it covers the
  name and the key opens it (`certs::received`, source `received`). It never renews one,
  so the expiry floor applies to it as to a file: three days out, the edge
  signs for the name itself rather than serve an expired certificate.
- **Routing and handshakes match one label**, exact name first:
  `RouteTable::resolve` and `CertResolver::find`. `a.b.apps.example.com`
  matches neither, as in TLS.
- **A wildcard file covers one label below it** (`certs::covers`), for a
  name whose certificate is read from disk: the resolver serves it the
  same way.

**Run on the VM node against Pebble, 2026-11-12.** Let's Encrypt's test
authority inside the VM, validating DNS-01 by asking the node's own name
server. The form accepted `*.apps.example.test` for a zone of the
service's project. The TXT was written, served and gone again within a
second, and the order took 0.8 s. The node then served:

- the wildcard to `foo.` and `bar.apps.example.test`, verified against
  Pebble's root and answered by the service;
- the local certificate and a 404 to `a.b.apps.example.test`;
- an exact name under the wildcard from another service, which won the
  route.

A restart ordered nothing new. Two refusals said what they should: a name
no zone of the project holds, and a star in the middle.

It found one fault, and it was in the name server, not the certificate.
hickory answers the A under `*.apps` and then decides whether the name
exists by looking only at the names it stores, so the AAAA beside that A
came back NXDOMAIN. musl asks both at once and gives up on any NXDOMAIN,
so the node's own check of the wildcard said the name did not resolve
while its zone was answering it. `infra::dns::Zone` wraps hickory's
handler and says a name a wildcard covers exists. The binary before it
refused the name on the VM and the binary after it resolved it.

Still not run against a real authority, nor between two nodes. The wait
for the other servers and the errand between two nodes are covered by
their parts' tests only.

### An agent reads and changes them too

Since 2026-12-21 (`docs/mcp.md`): an agent holding queries on a project
lists its zones and reads one, and one holding control makes a zone, adds
a record, asks what the registrar lists, and — after its person said yes
— removes a record or deletes the zone. Every one goes through the
commands the two consoles call, so the listener is told and the other
nodes that answer are sent the zone exactly as after a form.

Walking it on the VM found that a project's list of zones, and the
node's own, said "Answered" for a zone on a node whose DNS was off:
they read it off what the listener would load, and the zone's page
beside them said nobody answered yet. `infra::dns::answered_here` is
what all three ask now.

## What is left

- **Two nodes answering for one zone, verified on real machines.** The
  code is tested, and the VM cannot be a second public node.
- Records made for a service's hostname by themselves and importing a zone
  file — named in the plan and deliberately not in this one.

## Known limits

- **One public node is one machine**, whatever it is called. Two names for
  it satisfy a registrar that asks for two; they do not survive it stopping.
- A name inside a zone these nodes serve needs a glue record at that zone's
  registrar, and the node does not write the A record for it by itself.
- IPv4 only, because `lan::held()` is. AAAA records are still served.
- No DNSSEC, no zone transfers, no zone import.
