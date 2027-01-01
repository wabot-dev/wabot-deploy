# Databases

Postgres first, and the plan is written so the second engine is a table
of numbers and two strings rather than a second implementation.

## What it is for

A node can already run somebody's container. It cannot run their
**database**, and the gap is not one feature — it is four things the
platform has never had:

- **A volume.** `containers::remove` deletes the snapshot, and `run`
  calls it first. Every deployment today starts from the image, which
  is right for a stateless service and total data loss for a database.
  `platform::volumes` holds it: the row is the service's, the directory
  is the *replica's*, and the directory is derived from the container id
  rather than stored.
- **A memory ceiling.** Nothing writes `linux.resources` into the OCI
  spec, so every container may take the whole machine. On a one-core
  box with no swap, one Postgres with default settings is the node.
- **A role per copy.** A replica of a web service is interchangeable
  with its siblings — that is what makes the edge's round-robin
  correct. A copy of a database is *not*: one accepts writes and the
  rest follow it.
- **A path between two nodes that are not each other's authority.** A
  standby has to dial its primary. See "Two things not to discover
  late".

## A database is a service, and the difference is a row

`service` and `replica` already carry deploying, reconciling,
observing, placing elsewhere, reporting back and eviction. A database
reuses all of it:

- `service.kind` says `postgres` instead of `container`.
- A `database` row holds what only an engine has: version, preset,
  credentials, which slot is the primary.
- Slot 1 is the primary; every other slot is a read-only standby. The
  slot number already means one thing across the whole network, which
  is exactly what a role has to.

What a database does **not** get is a hostname. An edge terminates TLS
and proxies HTTP; Postgres speaks its own protocol on a TCP socket.
Refusing the hostname outright also sidesteps the trap in the paragraph
above — nothing can ever round-robin a write to a standby, because no
route ever names one.

## The presets

`platform::postgres` is pure and holds this table.

The operator picks how much RAM the database may have. That one choice
sets the cgroup limit **and** the engine's own arithmetic, because
setting only the first is how a database gets OOM-killed on startup:
`shared_buffers` defaults to 128 MB, which alone exceeds three of the
sizes below.

| Preset | `memory.max` | `shared_buffers` | `effective_cache_size` | `work_mem` | `maintenance_work_mem` | `max_connections` | `/dev/shm` | `max_wal_size` |
|---|---|---|---|---|---|---|---|---|
| 64 MB | 64 MiB | 16 MB | 32 MB | 1 MB | 8 MB | 10 | 16 MB | 256 MB |
| 128 MB | 128 MiB | 32 MB | 64 MB | 2 MB | 16 MB | 20 | 32 MB | 256 MB |
| 256 MB | 256 MiB | 64 MB | 128 MB | 2 MB | 32 MB | 40 | 64 MB | 512 MB |
| 512 MB | 512 MiB | 128 MB | 256 MB | 4 MB | 64 MB | 60 | 128 MB | 512 MB |
| 1 GB | 1 GiB | 256 MB | 512 MB | 4 MB | 128 MB | 100 | 256 MB | 1 GB |
| 2 GB | 2 GiB | 512 MB | 1 GB | 8 MB | 256 MB | 150 | 512 MB | 2 GB |
| 4 GB | 4 GiB | 1 GB | 2 GB | 16 MB | 512 MB | 200 | 512 MB | 2 GB |

The 64 MB row is the arithmetic, not an offer. **128 MB is the floor**,
for creating one, resizing one and restoring one: in 64 MB the kernel
killed `initdb` in its post-bootstrap, and it got through only on a
retry (`postgres::INITDB_FLOOR`). A database already initialised does
run in 64 MB, and settings offered it for a while; Jorge took it off on
2026-11-12, because a size settings had and the new-database form did
not read as one the form had lost. A database made at 64 MB before then
keeps it, and its page shows it, until somebody chooses another.

`shared_buffers` is a quarter, `effective_cache_size` a half,
`maintenance_work_mem` an eighth and `/dev/shm` a quarter bounded to
16 MB–512 MB. The three that are not a fraction are `work_mem`,
`max_connections` and `max_wal_size`: each of those is multiplied by
something the ceiling does not know about — how many sorts a query
runs, how many clients connect, how much churn a workload makes — so a
fraction would be a formula pretending to an accuracy it does not
have.

Four things about the numbers, each of which is a mistake somebody
makes once:

- **`effective_cache_size` is half the limit, not the usual 75 % of the
  machine.** Inside a cgroup the page cache is charged to the cgroup,
  so the planner's idea of "free cache" cannot exceed what the limit
  allows — and the limit is also holding `shared_buffers`.
- **`/dev/shm` is currently a hard-coded 64 MB** in `runtime::spec`,
  which is Docker's default and the reason parallel query is the
  classic Postgres-in-a-container failure. It follows the preset here.
  A tmpfs page is charged to the cgroup that wrote it, so the limit
  still bounds it; the size is a cap, not a reservation.
- **`max_wal_size` is disk, not RAM,** and it is in the table anyway:
  the preset is the "this is a small box" knob, and a 1 GB default WAL
  on a node that has a 64 MB database is the same misjudgement one
  layer down.
- **Parallel query is off below 1 GB** (`max_parallel_workers_per_gather
  = 0`). Each worker is a process and a shm segment.

The limit is written as both `memory.limit` and `memory.swap` in the
spec, which crun turns into `memory.max` and `memory.swap.max = 0`. The
test node has no swap at all, so this only makes the intent explicit —
on a node that has some, a database quietly swapping is worse than one
that is refused the memory, because the first is invisible.

`memory_limit` is a column on `service`, not on `database`. Capping a
web service is the same operation and the same code; only the second
half of the preset — the engine's arithmetic — is Postgres's.

## Postgres, concretely

**The image comes from Docker Hub.** `docker.io/library/postgres:<major>-alpine`,
written out in full because containerd does not do Docker's
familiar-name normalisation: `postgres:17` is a reference to a registry
called `postgres`, and only the fully-qualified form resolves.

**Or from wherever somebody says, at their own risk.** "Use my own
image" on the form takes a reference instead, for the operator and for
a tenant alike. It exists for extensions the official image does not
carry — `docker.io/pgvector/pgvector:pg17-trixie` is pgvector, for
retrieval — and the form says, in the warning colour, that nothing about
it is guaranteed. Four things hold it together:

- **The version is still chosen.** It is what `initdb_arguments` reads,
  what the page says and what a restore must match, and an image cannot
  be asked for it before it has been pulled.
- **The image is asked before anything starts from it.** An image built
  on the official one declares its major (`PG_MAJOR=17`, `MYSQL_MAJOR=8.4`
  — read off `postgres:17-alpine`, `pgvector/pgvector`, Timescale's
  Alpine image and `mysql:8.4`). One that declares another is refused
  with a sentence on the copy's row, before the certificate step's
  `chown` container — because 16 under a row that says 17 initialises,
  starts and answers, and nothing else would ever notice. One that
  declares nothing is let through.
- **A restore takes the original's image**, not the default for its
  version. It used to derive it, which was right while there was one
  image per version: a pgvector copy would have been unpacked by
  Alpine's user 70 into files Debian's 999 wrote, under another C
  library's collation.
- **The image is as fixed as the version.** Nothing edits it, for the
  same reason: moving a data directory between Alpine and Debian is a
  dump and a load, not a change of tag.

What it does not do: a standby on another node is sent no credential,
so an image only a private registry serves will not start there; and
a backup does not copy a public image, so a restore depends on its
publisher still serving the tag.

**Alpine, for the size.** ~80 MB against ~150, on a node where
`deploy.sh` already takes 25 minutes. The cost is musl's collation: a
database seeded on one variant and moved to the other needs a reindex.
Nothing here moves one, and this is the note that says so before
somebody does.

**The major version is pinned and immutable.** `17` selects the tag;
minor updates arrive by re-pulling it. Changing the major is a data
migration, not an image change, and is refused with that as the reason.

**Tuning is delivered as arguments, not as a file.** The image's
entrypoint ends in `exec postgres "$@"`, so `-c shared_buffers=32MB`
reaches the server and is visible in `ctr containers info`. The
alternative — writing `postgresql.conf` into the volume — is a second
source of truth that the next deployment has to reconcile against.
This required one new field: `ContainerRequest.args`, appended to
whatever command runs, where `command` replaces it.

**`PGDATA` is a subdirectory of the mount.** `/var/lib/postgresql/data/pgdata`,
which is the documented workaround for `initdb` refusing a bind-mounted
directory that is not empty or not owned by it.

**`pg_hba.conf` is written by the node, on every deployment.** The
image appends `host all all all scram-sha-256`, and `all` in the
database column **does not match a replication connection** — so
replication with the stock file is refused with a message about no
matching entry. The node writes the whole file into a config directory
mounted read-only and passes `-c hba_file=…`; it is rebuilt from the
current rows each time, so it is convergent rather than remembered:

```
local   all           all                     trust     # the entrypoint's own socket
host    all           all   10.42.<idx>.0/24  scram-sha-256   # the project's bridge
host    replication   <repl>  10.42.0.<n>/32  scram-sha-256   # one line per standby's node
```

The entrypoint's temporary server is started with the same arguments,
so the `local … trust` line is not a convenience — without it `initdb`
never finishes.

**The replication role is not the superuser.** A node holding a read
replica already has every byte of the database on its disk, so the
superuser password would buy it nothing it does not have — except the
ability to *write* to the primary, which is precisely what a read
replica must not be able to do. The role is created by a generated
`docker-entrypoint-initdb.d` script, which runs once, at initdb. Every
wabot-managed Postgres therefore has it from birth, whether or not it
ever gets a standby; adding one later needs no SQL against a running
server, and so needs no Postgres client in this binary.

## Reaching a database

Two ways, and they answer different questions.

**From inside the project: a fixed address.** The `/24` a project's
bridge is carved from is split — `.2` to `.199` is what `host-local`
allocates from, and `.200` upward is the node's own to hand out for
things whose address is written down somewhere. The address goes to CNI
as `CNI_ARGS=IP=…`, so a redeployed database keeps the connection
string it had; left to itself `host-local` hands out the lowest free
one, which is stable only while nothing else churns.

The first version of this bounded `host-local` to the low band and kept
the high one out of its sight, on the model of the two port ranges —
where the allocators cannot collide *by construction* rather than by
both remembering to check. **That does not work, and it would have
failed on the first database ever deployed.** `host-local` matches a
requested address against its configured ranges, not against the
subnet, so an address outside them comes back as `requested IP … not in
range set`.

Both bands are therefore declared, as two ranges in one range *set*,
low first — one set yields one address, and the allocator walks its
ranges in order. The separation is by order rather than by
construction, and it holds until the low band is exhausted: 198
containers in one project on one node, at which point an automatic
allocation spills into the high band and could take an address a
database holds. Spilling beats refusing a 199th container, and the
collision surfaces as an ADD that fails by name rather than as a
container quietly answering on somebody else's address.

**From outside: a published port,** the existing `port` row with
`host_port` set. Behind a confirmation, because publishing 5432 on
`0.0.0.0` is what it says it is. One consequence to fix along the way: a
published port is a column on `service`, so two copies on one node
would both claim it. For a database the copies are not interchangeable
anyway — publishing names a *replica*.

### Users beside the administrator

Until 2026-12-31 the administrator was the only way in, so every service
that read one table held what could drop them all. A PostgreSQL database
has users now, each with `read`, `write` or `all`, made for a service by
its connection or by a person on the database's page, and written into
the running server without restarting it. How they are held, why two of
PostgreSQL's own roles do it, and what MySQL and Valkey still lack:
[`connections.md`](connections.md).

## Read replicas

A standby is seeded with `pg_basebackup` into its own volume, then
started from it. Three decisions:

**The seed runs as a container of its own** — the same image, the
command replaced, the volume mounted, run to completion and its exit
code read. It writes its own output to a file in the volume, which the
node reads and puts on `replica.last_error` when it fails. containerd
discards a task's stdio unless it is given somewhere to put it, and a
base backup that fails silently is a standby nobody can explain.

**Skipped when the volume already holds a database.** Convergent, like
every other step: the question is "is there a `PG_VERSION` here", not
"have I done this before".

**Retried locally, with a deadline.** The primary is running before the
standby is asked for, but running is not accepting connections —
`initdb` takes seconds. The seed retries for five minutes and then
records why it gave up. It does **not** re-queue an errand: a failure
is an answer, and this codebase's rule is that retrying is something
somebody asks for.

**`standby.signal` and `primary_conninfo` come from the row, not from
`pg_basebackup -R`.** `-R` writes the conninfo into the volume, where it
becomes a remembered fact that goes stale the moment anything about the
primary changes. The node writes the signal file and passes
`-c primary_conninfo=…` on every start, recomputed from the current
rows. The password is inline in it, and therefore visible to `ps`
inside a container that already holds the whole database.

**Each standby holds a replication slot** named for its slot number,
created by the base backup (`-C -S`), with `max_slot_wal_keep_size` set
to twice `max_wal_size`. Without a slot, a standby that is down long
enough breaks and needs re-seeding. With an unbounded one, a standby
that never comes back fills the primary's disk. The bound turns the
second failure into the first, visibly.

## Across nodes

The standby dials the primary at **the primary node's overlay address
and a port bound to it** — never the container's own, for the reason
phase 7 already records: a bridge address names a different container
on every machine.

The errand carries everything, because the receiving node can look
nothing up: the image, the preset, the role, the conninfo, the
credentials, and the **peer** — the other node's public key, overlay
address and endpoint if it has one.

### The ordering problem, and why there is a dispatcher

The port the primary answers on belongs to the node running the
primary: it comes out of that node's port space, and it travels home on
a report. So when the primary is on B and a standby is wanted on C, the
node that owns the database cannot write C's errand at the moment
somebody clicks — it does not know the port yet.

So a database's errands are **recomputed rather than emitted**:
`databases::dispatch` builds what each node should be told from the
current rows, and queues it only when it differs from what that node
was last told. Called after a placement change, after a report that
moved something, and at boot. This is the same shape as the six bugs
`docs/network.md` records — derived state whose input arrives over the
network — except deliberately, and with the recomputation written
first.

Comparing against the last errand is what keeps a 15-second report loop
from queueing an errand every 15 seconds. It needs the errand to say
what it was *about*, so `errand` gains a `subject` column — which the
errands page wanted anyway.

## Two things not to discover late

**The overlay is a star, not a mesh.** `tunnel::peers` builds the peer
list from this node's `node` table, and a join writes exactly one row on
each side: the joiner learns its authority, the authority learns the
joiner. Two nodes enrolled by the same authority have never heard of
each other and have no WireGuard session. Phase 7 did not notice
because the verified topology had the owner as the edge, so every
conversation had the authority at one end.

A database whose primary is on B and whose standby is on C is exactly
the case that has no path. The fix is the peer in the errand: a node
told to hold a standby is told who to open a tunnel to, writes the row
and calls `tunnel::ensure`. Both ends need it — WireGuard requires each
side to hold the other's key — so both get an errand.

And one case has no fix in software: if neither node has an endpoint
the other can dial, there is nothing to hole-punch through and no
session can exist. Dispatch refuses that pairing with that as the
reason, rather than queueing an errand that can only ever time out.

**A push token is currently offered to whatever registry the image
names.** `send_there` mints a token for *this node's* registry and puts
it in the errand against the host in the image reference. For
`docker.io/library/postgres`, that sends a wabot registry credential to
Docker Hub. Nothing has hit it because placing a public image on
another node is not something anybody has done yet — and it is the
normal case for a database. The credential becomes optional in the
payload and is minted only when the registry is this node's own.

## What phase 4 turned out to need, and what it did not

**The peer in the errand was not needed for these two nodes.** The
overlay is a star and two leaf nodes have never heard of each other —
that stands, and it is written below. But the pair this is tested on is
*not* two leaves: Alpine joined Ubuntu, so they are each other's peers
with a live handshake. Cross-node standbys work between an authority and
one of its members with no peer distribution at all. It is leaf-to-leaf
that still has no path, and no test node is one.

**The primary's address is told, not derived.** A node holding a standby
has no row for the primary and never will, so `database.primary_endpoint`
is where the errand's answer lands. `NULL` means "work it out", which is
what the owning node does. Two ways to the same address, and the shape
`replica.node_id` already uses for "here".

**The errand is recomputed rather than emitted.** The port the primary
answers on comes out of the owning node's port space and is assigned
when the primary deploys — so an errand written at the moment somebody
clicked would carry an address that did not exist. It is rebuilt after
every deployment and queued only when it differs from the last one,
which needs `errand.subject` to say which database it is about. One node
can hold standbys of two.

**A second primary is refused at the far end.** An errand naming the
primary's slot is a mistake on the sending side, and two databases taking
writes under one name is not something anything downstream could
reconcile — not the replication slot, not the reader, not the operator.

## The `store` capability

Running somebody's container and holding somebody's data are different
things to agree to, and a node may reasonably want the first without
the second. `store` is granted and revoked on its own, like `host` and
`edge`, and the collector refuses a database errand without it.

It is **not** backfilled onto existing joins. A node that agreed to run
containers last month did not agree to keep a copy of a database, and a
migration that decided otherwise would be the wrong kind of quiet. The
two test nodes need a re-join to grant it — which phase 8 needs anyway,
since the terms screen has never been exercised.

## Phases

| | Phase | Delivers | State |
|---|---|---|---|
| 0 | Volumes | A directory per replica, mounted, surviving redeployment; removed with the service, behind a confirmation | **done**, verified on a node |
| 1 | Memory | `service.memory_limit`, `linux.resources` in the spec, `/dev/shm` following it, the preset selector | **done**, verified on a node |
| 2 | Postgres here | `database`, the kind, the Docker Hub default, tuning arguments, generated credentials, the connection string, the fixed address | **done**, verified on a node |
| 3 | Standbys here | The seed container, the replication slot, slots 2..n on this node | **done**, verified on a node |
| 4 | Standbys elsewhere | `store`, the database errand, the dispatcher, the conninfo over the overlay | **done**, verified between two nodes |
| 5 | Health | Replication lag and "this standby stopped following", which today nothing would notice | |

Phases 0 and 1 are worth having on their own: every service gets a
memory ceiling, and a volume is what half the images on Docker Hub
expect.

## What the nodes said

**Phases 0 to 2 are verified on the Ubuntu node**, on 2026-08-12, with a
256 MB PostgreSQL 17 created from the console in a project of its own.
What the machine confirmed, and each of these was an open question:

- **`memory.max` is `268435456` and `memory.swap.max` is `0`**, read out
  of the cgroup the container is in. The ceiling is real, and the
  arithmetic reached the engine: `shared_buffers` reads `64MB` and
  `max_connections` `40` from inside the server.
- **`hba_file` reads `/etc/wabot/pg_hba.conf`** from inside the server,
  so the file the node generates is the one it is actually using — and
  `initdb` finished, which is what the `local … trust` line is for.
- **`initdb` ran into the bind mount.** `PG_VERSION` says 17 in
  `…/volumes/db-test.orders/data/pgdata/`, with `PGDATA` one level below
  the mount point as intended.
- **The reserved address held, twice.** `10.42.2.200` on the first
  deployment and the same one after the container was killed and
  reconciliation brought it back.
- **The data outlived the container.** A row written at 17:50:31 was
  still there after a `SIGKILL` and a redeployment, and
  `PG_VERSION`'s creation time stayed at 17:46:14 — so the entrypoint
  found the directory and did not initialise it again. That is the whole
  of what a volume is for, and it is also what a standby will depend on.
- **The arguments are what the code says**, entrypoint intact in front:
  `docker-entrypoint.sh postgres -c listen_addresses=* -c hba_file=… -c
  shared_buffers=64MB …`.

**And one thing was wrong, in the way only a node can show.**
`CNI_ARGS=IP=…` — one of the two documented routes to `host-local` — is
refused by the chain: the `bridge` plugin parses `CNI_ARGS` into a
struct that knows `MAC=` and nothing else, and answers `ARGS: unknown
args` to anything else, so the variable never reaches the allocator it
was meant for. Every database's first deployment would have failed on
it. The address travels in `args.cni.ips` inside the config instead,
which the plugin was asked about directly: the exact address on
request, the same one again after a DEL, and `failed to allocate all
requested IPs` for one outside both ranges.

`doctor` also printed `volumes 2` on a node with two containers and no
storage at all — the container count under the wrong word. A report that
says something untrue is worse than one that says nothing.

**The Docker Hub pull works.** `docker.io/library/postgres:17-alpine`
resolved, pulled and unpacked on the Alpine node in 8.5 seconds,
anonymously, through the transfer service. It also settled three design
questions at once: the image's command is
`["docker-entrypoint.sh", "postgres"]`, so appending `-c …` is right and
replacing the command would have thrown the entrypoint away; its `User`
is root, so the entrypoint can `chown` the data directory; and it
declares 5432.

**A Postgres container with no password and no volume exits 1 in two
seconds.** Which is what a standby with an unseeded data directory will
do — the safe failure rather than a second primary accepting writes
into a copy of somebody's data.

**Neither test node can link this binary any more.** `rustc` compiling
the final crate under thin LTO was OOM-killed on the Ubuntu node at 571
MB of anonymous RSS — `--profile node` exists to avoid exactly that and
no longer does — and the Alpine node reached 100 % of its 512 MB of
swap on the same step before it was stopped. `CLAUDE.md` already lists
"building happens on the node" as open, with a static musl binary built
elsewhere as the clean way out; it has stopped being a preference. The
verification build was made with `CARGO_PROFILE_NODE_LTO=false` and
sixteen codegen units, which is the same optimisation level in pieces
that fit.

**The published port is verified** (2026-08-13): a port from the free
range on the Ubuntu node, `sslmode=verify-full` against the database's
own qualified name from the Alpine node over the internet, on a
certificate a public authority signed. It was in the list below for a
week after it had been done.

**Phases 3 and 4 are verified across both nodes** (2026-08-13), one
database owned by Ubuntu with a standby beside it and a second on
Alpine. `pg_stat_replication` on the primary shows both — `10.42.2.254`
over the project bridge and `10.42.0.4` over the overlay — `streaming`,
and the remote copy answers `pg_is_in_recovery() = t`. Both nodes run
the identical static musl binary, checked by sha256.

**Two of the four things that went wrong were only visible with two
nodes**, and both are the shape phase 7 already named — derived state
that nothing recomputes when its input arrives over the network:

- **`sslmode=disable` in the standby's conninfo**, left there from
  before `hostssl` became mandatory. The standby dialled, the primary
  refused it for lack of encryption, and *nothing said so* except the
  primary's own container log — for hours, on both standbys. The two
  functions that build a connection string now have a test asserting
  they agree with each other, because the disagreement is what hid it.
- **The copy named itself under the *holding* node's domain.** So the
  same database had a different qualified name on every machine that
  held a copy, each with a certificate matching only its own, and no
  single connection string reached it — which is the whole point of a
  qualified name. `psql` said `server certificate for "orders" (and 5
  other names) does not match host name
  "orders-ro.db-test.wabot-deploy-testing.dev.tobaw.shop"`. The owner's
  domain travels on the errand now (`0032_owner_domain`), and the
  hosts file and the certificate are both built from it. Verified after
  the fix: `sslmode=verify-full` against the owner-qualified name
  succeeds on **both** copies, writable on Ubuntu and read-only on
  Alpine.

The second one had three separate causes stacked, and the first two
were silent: `adopt` read the domain off the errand into its parameter
tuple and left the column out of the `INSERT` — a bound value nobody
uses is not a warning — and `dispatch_standbys` ran only on a
deployment, so a payload that gained a field reached nobody until
something redeployed. Reconciliation recomputes the errand at boot now;
`queue_if_changed` makes the pass free on the boots where nothing moved.

## Lowering the preset breaks the standby, and nothing local could tell

Reported from the node (2026-08-15): a 256 MB database moved to 64 MB in
settings. The primary restarted at the new rung without a complaint; the
standby beside it aborted recovery and stayed down.

```text
FATAL:  recovery aborted because of insufficient parameter settings
DETAIL: max_connections = 10 is a lower setting than on the primary
        server, where its value was 40.
```

The rule is not the one it reads as. A standby's `max_connections` has
to be at least the primary's value **recorded in the log it still has to
replay**, not the primary's value now — and the record that says 40 is
sitting in the log ahead of it, so it cannot get past the thing that
would tell it the primary is at 10. The directory is finished, and no
restart, retry or wait moves it.

Three things about the shape of this, because it is not one bug:

- **The ladder was doing exactly what it was designed to.** `tuning`
  gives the 64 MB rung ten connections and the 256 MB rung forty. Both
  copies get the same number from the same row, so they are always
  equal — it is the *transition* that is impossible, not the state.
- **Only downwards.** A standby may run above the primary and never
  below it, so raising the preset was always safe.
- **The primary is fine and says nothing.** It is a fresh start with a
  new value; the write-ahead log gets a parameter record and life goes
  on. Everything that is wrong is inside the copy.

What the node does now is ask the volume rather than work out what
changed: `.wabot-max-connections` beside the data directory records what
this copy was last started at, and a standby whose ceiling has come down
has its `pgdata` thrown away and copied from the primary again — which
is already at the new rung, so the new copy has no such record in it.
Asked of the thing rather than of the history, because the machine
holding a copy may have been switched off when the operator lowered the
rung and an errand that arrives days later has to reach the same answer.

A volume with no record is one seeded before this existed: left alone,
and given a record from then on. Copying every standby on the node once
on upgrade is a worse answer than the one case somebody has reported.

**No test could have found this.** It needs a primary with a standby
following it, a preset change, and a second start — three node runs, and
the failure is inside PostgreSQL's own recovery check.

And the obvious way out of it did not work either. Jorge took the copies
to one and back to two, which should be a new standby and a new copy of
the primary, and got the identical failure back: **the row went and the
directory stayed**. A slot filled again gets the same container id, so
the volume left behind was adopted rather than seeded — the second
standby *was* the first one's data directory.

Not deleting a volume is the right rule for the one copy of something,
and it is exactly backwards for a standby: that directory holds a copy of
the primary and nothing of its own, and adopting a stale one fails in two
ways that both read as the database being broken — the parameters above,
and a replication slot dropped meanwhile whose write-ahead log the
primary has long since recycled. So `forget_replica` takes the directory
with the row, for a standby and never for the primary, and both places
that drop a replica go through it: the placement form here, and a node
being told elsewhere that a slot is no longer its.

## What has not been run on a node

Everything above passes `cargo fmt`, `cargo clippy -D warnings` and 771
tests. What is left unverified:
- **Reading a remote pool from a third node.** A node that holds no
  copy has no address for one: `orders-ro` resolves inside the project
  that holds it and nowhere else. That is naming's phase 4.
- **Promotion.** Nothing writes `database.primary_slot`. Noticing a
  standby that stopped following is done — see below — and promoting one
  is deliberately still a person's decision.
- **A preset lowered while a standby follows.** The volume carries its
  ceiling now and a copy whose ceiling comes down is seeded again — but
  what has run on a node is the seeding, reached by removing the copy
  and adding it back. The automatic path has never fired.
- **The errand a new node sends an old one.** A `host` errand for an
  image from a registry that is not this node's own now omits the
  credential, and a node old enough to require it answers "that is not
  a host errand". Both nodes are current, so nothing exercises it.

## Open, and deliberately not decided yet

- **No failover.** `database.primary_slot` exists so that promoting one
  is a row rather than a migration, and nothing writes it. A promotion
  that the node performs on its own is a way to end up with two
  primaries.
- **No backups.** A volume on one node is not a backup, and a read
  replica is not one either — a `DROP TABLE` replicates in
  milliseconds.
- **No password rotation.** The replication role's password is set at
  `initdb` and there is no SQL path to change it without a Postgres
  client in this binary.
- **No connection pooler.** `max_connections` on the 64 MB preset is 10,
  and something has to be the thing that says so.
- **Reading replication state needs a Postgres client.** Phase 5 is
  where that dependency gets argued for; until then the console shows
  the container's state, which does not know whether replication is
  following.


## Phase 5: noticing a standby that stopped following

A standby can be up, healthy by every measure this node had, and no
longer replicating. The container runs, the process answers, memory and
CPU and disk all read normally — and the data is frozen at whatever
moment it stopped. Somebody reading from it gets answers, and they are
old, and nothing said so.

### Asked of the primary, and about slots

`pg_replication_slots`, not `pg_stat_replication`. The second lists
standbys that are **connected**, so one that stopped following is simply
absent — and absence cannot be told from a standby nobody ever created.
A slot is a row either way and carries `active`.

It also carries the consequence: `restart_lsn` says how much
write-ahead log the primary is holding for that slot. An inactive slot
makes the primary keep WAL until `max_slot_wal_keep_size`, after which
the slot breaks and the standby has to be seeded again — so this is the
number that distinguishes "reconnect it" from "it is already too late".

### The image's psql, not a client in the binary

The dependency argued for twice and deferred twice, decided by
measurement:

| | |
|---|---|
| the image's `psql`, one container per ask | **134 ms**, measured on the node |
| `tokio-postgres` in the binary | **21 new crates**, fifteen of them to do SCRAM-SHA-256 |

Three things settled it, and the first is that **this node already does
exactly this**: `seed_standby` runs the same image with `pg_basebackup`
instead of the server, and the traps are already written down. The
second is that the client version then always matches the server's,
where a pinned crate and a Postgres 18 age apart. The third is the
promise at the top of this document — that a second engine is a table of
numbers and two strings. A Postgres client in the binary helps MySQL not
at all; MySQL's client comes in MySQL's image.

That also corrects an entry below: "no SQL path to change [the
replication password] without a Postgres client in this binary" is
wrong. There is one, by this road, and `pg_promote()` for a future
promotion is the same.

### Three states, because NULL is one of them

`replica.following` is NULL until somebody has asked. A node that has
just started, or one whose primary is on another machine, has no
opinion — and rendering "not following" for a copy nobody has asked
about would be the page inventing an outage. Only `Some(false)` shows
the badge.

### What it does not do

**Only the primaries on this node.** A database whose primary lives
elsewhere is that node's to ask, and the answer would have to travel —
the shape reporting already has, and where this goes when promotion
exists. Today every primary is on the node that owns the database,
because nothing moves one.

**And it still does not promote.** A node that decides on its own that a
machine it cannot reach is dead will eventually decide it during a
partition, and two primaries is worse than an outage somebody was told
about.


## Point-in-time recovery, verified on the node

A database can be taken back to a moment: `wabot-deploy restore orders
--to "2026-08-17 00:16:45"`. Verified end to end on the Ubuntu node —
three rows created, a base backup taken, the rows deleted, and the
restore brought them back while the original stayed empty and serving.

Postgres's own account of it:

```text
redo starts at 0/18000290
restored log file "000000010000000000000019" from archive
recovery stopping before commit of transaction 767, time 00:17:51
selected new timeline ID: 2
database system is ready to accept connections
```

### A copy beside the original, never the original rewound

Rewinding is irreversible — everything after the chosen moment is gone,
which is exactly what somebody hunting one dropped table does not want —
and it leaves the read-only copies ahead of their primary, needing to be
seeded again. A copy costs disk and nothing else.

`recovery_target_action = promote`, so the copy finishes recovery and
opens for writes on a new timeline. The default is `pause`, which for a
database being restored into a console is a server that comes up
refusing connections with no obvious way out of it.

### What it is made of

| | |
|---|---|
| the anchor | `pg_basebackup -Ft -z`, taken from a read-only copy when there is one |
| the log | the primary's own `archive_command`, gzipped, one segment a minute |
| the reach back | the oldest base backup kept that holds this database |
| the reach forward | the last archived segment, which is **not** "now" |

Both directions are on the database's page, and three of the four
answers it can give say "not what you think". The one worth its own red
badge is log arriving with no base backup to replay it onto: the archive
fills, the disk goes down, every reading is normal, and it recovers
nothing. Since 2026-11-21 such an archive keeps what was archived within
the window and one interval of the schedule, because the backup anchoring
its start may have been sent elsewhere, and nothing older.

### Five things the node taught, and no test could

- **The archive directory has the TLS key's fault.** Made by the node as
  root, written by a server that is not. `archive_command` reported exit
  code 1 and nothing else — Postgres says the command failed, never what
  the shell thought of it.
- **`archive_timeout` is a floor.** The switch is made by the
  checkpointer when it next wakes: measured at two to three minutes for
  a value of sixty seconds. A horizon must be the time of the last
  archived segment rather than "a minute ago".
- **An idle database archives nothing**, and that is correct — the
  timeout forces a switch only when there has been activity.
- **A backup taken with `--out` elsewhere was invisible to `restore`**,
  which answered "no backup on this node was taken before that moment".
  True, and read in the middle of a recovery as "you have nothing", by
  somebody holding it in their hand. `--from <path>` names one.
- **A name is not a database.** The archive was `wal/<container id>`,
  the one directory meant to outlive what wrote it, so it was the one a
  name could outlive too. On node-0 (2026-11-02) a database deleted and
  made again under its name inherited its predecessor's archive: owned
  by the old image's user and holding a `…0001.gz` the new one would
  also write. `archive_command` refuses to overwrite a segment, so it
  refused every one, Postgres kept them all, and the disk filled in
  twelve hours with nothing on any page. Now:
  - the archive is `wal/<service id>`, which a new database never shares;
  - deleting a database discards its archive with its volume;
  - each copy in a backup's manifest names its service, and a restore,
    the window's reach back and the pruning take only a copy of *this*
    database — a predecessor's position would otherwise have decided
    what the new one's archive keeps. A copy taken before copies said so
    is still restored from at its container id's word, and prunes
    nothing;
  - `reconcile` renames an archive still named after its container,
    unless a segment in it predates the database, and `leftovers` names
    what was left;
  - a server with a segment waiting more than ten minutes for the
    archive (`pg_wal/archive_status/*.ready`, read off the node's disk)
    is on the database's page, on the node's list of what needs
    somebody and in `doctor`, beside a disk under a tenth free.

### What it still does not do

**Restore a node**, as opposed to a database. The identity question —
same node or new one — is written in `docs/roadmap.md` §5 and the
manifest already carries what it needs. **And no remote destination
yet**: a backup on the same disk protects against nothing that has ever
happened to a disk.

## A database with no read replica could not be backed up

Found on `node-1` on 2026-08-22, by running `wabot-deploy backup` there
after the console gained a backup schedule. `pg_basebackup` was refused:

```
FATAL:  no pg_hba.conf entry for replication connection
        from host "10.42.2.1", user "wabot_replication", SSL encryption
```

**`10.42.2.1` is the bridge gateway**, and that is where the node's own
work arrives from: `backup` runs `pg_basebackup` in the host's network
namespace, so it has no bridge address of its own. The `hostssl
replication` lines were built from the standbys — every node holding one,
plus this project's `/24` when a standby runs *here* — and a database with
no read replica produced **no replication line at all**. So the one
database on that node had never been in any backup taken there.

Three things about the fix, in `deploy::replication_sources`:

- **The gateway is always admitted**, standby or not, because the node
  takes base backups of every managed database it runs.
- **A `/32`, not the subnet.** The gateway is an address no container can
  be given, so admitting it grants nothing to anything on the bridge. The
  subnet is still added for a local standby, whose *streaming* connection
  comes from its own container address.
- It is a pure function now, so
  `the_node_may_take_a_base_backup_of_a_database_with_no_standby` can ask
  it directly. The composition was fifteen lines inside `prepare_engine`
  and nothing could reach it.

**The second fault is the one that made the first invisible**: `backup`
compared managed services against volumes copied, printed "1 of 1
database(s) were NOT copied", and then **reported success**. A schedule
whose whole point is that nobody reads the narration would have written
"last good" on a backup holding no database, every night. `back_up_engines`
now returns what it copied *and* what it missed — a database running on
another node is `Ok(None)` and not a miss, which is why counting could
never have been right — and a run that missed one comes back as an error:
the row, the Backup tab, the attention card and `doctor` all say so, and
the command exits 1.

`pg_hba.conf` is rewritten on every deployment, so the fix reaches a
database when that database is next deployed.

**Verified on `node-1` the same night.** Redeploying `coffe-db` wrote
`hostssl replication wabot_replication 10.42.2.1/32`, and the next
backup — taken from the console's own button — holds
`volumes/coffe-store.coffe-db/{backup_manifest, base.tar.gz,
pg_wal.tar.gz}`: 4.6 MB, and `doctor` reads `last good … 1 volume(s)`
where it had read `LAST FAILED`. A database that had never been in a
backup on that node is in one.

## A database that was stopped was in no backup

Found on the VM node on 2026-12-23, by pressing "Back up now" with a
database stopped to make room for something else. The narration said

```
  database    pushes.ledger — runs elsewhere, and is that node's
```

of a database whose only copy was on that machine, the manifest held no
entry for it, and the backup read as good. `back_up_engine` asked one
question — is there a copy here with an address — and answered "no copy
of it is here" when there was none, which is also what a stopped one
looks like: stopping removes the container and clears the address, and
the row stays. So a database somebody stopped was left out of every
backup taken until it was started again, and retention dropped the last
one that held it on its own schedule.

**It is copied as its files lie.** The engine's own tool needs a server
to ask, and starting one to take a backup would write to a database
somebody stopped. With nothing running, a file copy is not a copy taken
mid-write: it is what the engine left, which is what it opens — after a
clean stop, and after a crash by the recovery it is built to do. What
decides, in `deploy::taking`:

- **a copy here that answers is asked**, as before, a standby before the
  primary;
- with none answering, **the primary's directory when the primary is
  here** — never a standby's, which holds what it had replayed when it
  stopped;
- a primary on another node is that node's, and the line that says so is
  true again.

The runtime is asked before the copy and after it (`Deployer::copy_at_rest`):
a task that is not stopped, or a containerd that will not say, is a
database NOT COPIED with the reason — and one started while its files
were being read has its copy removed, because `restore-node` puts back
every directory a backup holds. A database that has never started holds
nothing and is said so, without counting as a miss.

**The copy is `volumes/<project>.<service>/data/…`**, the volume as it
was, where a running one leaves `base.tar.gz`, `dump.sql.gz` or
`dump.rdb`. The manifest says `Consistent` of both, which is what the
word was for: nothing was writing it. `restore-node` copies every
directory back where it was, so this one comes back as the data
directory it is.

**And a restore into a copy reads either.** `Engine::backup_files` is the
tool's file and the file each engine's own start looks for —
`data/pgdata/PG_VERSION`, `data/data/mysql`,
`data/appendonlydir/appendonly.aof.manifest` — and whichever the backup
holds decides how the copy is made:

| | from its tool's file | from its files at rest |
|---|---|---|
| Postgres | two tarballs unpacked into `pgdata` | `pgdata` copied beside the place it goes and moved there last, without `postmaster.pid`, `postmaster.opts` and what was under `pg_replslot` |
| MySQL | the entrypoint loads the dump | `data` put in place and marked before the server starts; the entrypoint finds a database and initialises nothing |
| Valkey | the dump becomes the AOF's base, under a manifest naming it alone | `appendonlydir` whole: its base, what was appended after it, and its own manifest |

Postgres gets `recovery.signal` either way and replays the original's
archive from where its files stop, so a moment after the backup is still
reachable when the original went on running. A slot left in place would
have held log for a standby the copy never had, until the disk filled —
`pg_basebackup` leaves them out for the same reason.

An archive is not pruned against a copy at rest: it has no
`backup_manifest` to say where its log starts, and `sweep` deletes
nothing for a copy without one.

**What it costs.** The files are copied as they are, so the copy is the
size of the directory and not of what a tool would have written from it:
on the VM an almost empty Postgres was 94 MB at rest against 4.1 MB from
`pg_basebackup`, most of it log segments, and an empty MySQL 193 MB
against a 694-byte dump. Every backup taken while it is stopped holds one
of those, and to a bucket it goes as one object per file.

**Walked on the VM node the same day**, with the build before and the
build after. Before: three databases stopped, three lines saying "runs
elsewhere", a manifest with no volume in it and nothing said to be
wrong. After, for each of the three engines — a row written, the database
stopped, `wabot-deploy backup`, then "Restore into a copy" from its page:

- Postgres: `database system was shut down at …`, `starting archive
  recovery`, `selected new timeline ID: 2`, and the copy answered with
  the row, out of recovery, holding no slot.
- Valkey: the keys were in `appendonly.aof.1.incr.aof` and not in the
  base, which is the case a copy seeded from the base alone would have
  lost; the copy had them.
- MySQL: the copy went from the entrypoint's first line to `ready for
  connections` with no initialisation, marked, and held the row. It
  needed the VM's memory reserve lowered to fit 256 MB, and put back.

One backup held both shapes — the two that were running by their tools,
the stopped one as a directory — and a restore from each of the tools'
files still worked on that build. "Back up now" from the console took the
same copies. A copy at rest placed where `restore-node` puts it, owned by
root as it leaves it, started with its rows: the image's entrypoint gives
the directory back to the server's user.

**Not run**: `restore-node` itself; a copy at rest sent to and fetched
from a bucket or over SSH; a database started while its files were being
copied; a primary that is not slot 1.

**And what the same walk showed about `restore-node`, which is not
fixed**: a database that was *running* when its backup was taken comes
back empty on a machine that no longer holds its volume. `restore_volumes`
copies `base.tar.gz` and `pg_wal.tar.gz` into the directory named for the
container and says the deploy path unpacks them; nothing does. The row
says primary, the volume holds no `PG_VERSION`, and the entrypoint runs
`initdb`. Seen by placing a backup's two tarballs where `restore-node`
leaves them and starting the database: `PostgreSQL init process complete`,
and the table was not there. The node restores that were verified kept
their volumes on the disk, so nothing had to come back. MySQL's dump and
Valkey's are left beside an empty data directory by the same copy.

## Going back, from the page that says you can

The window card told an operator "any moment between these two" and there
was nowhere to go with it: `restore` was a command, so recovering meant an
SSH session in the middle of the thing being recovered from. Asked for by
Jorge, on the node, looking at that card.

The form is a page of its own, opened from the database's, and what it does
is what the command always did:

- **One database, into a copy.** Not the node's backup applied whole. A
  new service in the same project, the same credentials, its own name —
  and the original still running and still holding its own data. That is
  what makes it something somebody can press: nothing is taken away, and
  comparing the two is most of what a recovery is.
- **The moment is typed, in UTC**, in the spelling the window prints and
  `parse_target` reads. Not a `datetime-local` control: that submits the
  browser's own zone, and a restore an hour from where somebody meant is
  the failure this whole area exists to prevent. Empty means "as far as
  the archived log goes".
- **The form is absent when it could only refuse.** It appears when a
  backup on this node holds a copy of *this* database — which the window
  cannot answer, because the window measures the archived log and a log
  with no base backup under it reaches nothing.
- **The deployment is queued by the handler.** `restore_into` writes what
  to unpack and where to stop; the unpacking happens at the first
  deployment. An operator who pressed Restore asked for a database, not
  for a service they then have to notice and start.
- `restore_one` is the one implementation and both doors are thin over it.
  Its refusals are **typed**, not strings: two of them have a way out that
  only a terminal has — `--from <path>` for a backup that has been moved —
  and the console must not print a sentence about a flag it does not have.

**Not verified on a node yet.** The rows are covered by console tests,
including that a refused restore leaves no half-made database; what has
not run on a real machine is the unpack-and-replay that follows.

### And when the backup is not on the node any more

Asked straight after: with a schedule and a destination, **nothing is
here** — the local staging copy is removed the moment the transfer
succeeds, which is the whole point of having sent it. So the machine that
had been backing itself up all week would have told its operator it had no
backups. Three parts to the answer, and one of them was a bug already in
the tree:

- **The search has a second place to look.** `restore_one` reads this
  node's own root first, then whatever the plan names — a bucket, another
  machine, or a second disk here. The comparison is against the root, not
  `is_remote`: "somewhere else" is the question, and a local second disk
  is somewhere else.
- **The manifest answers "does it hold this database".** Not the disk:
  `back_up_engines` writes one entry per volume it copied, so a database
  it could not copy is absent from that list — and that makes the question
  answerable of a bucket for the price of a listing and a few hundred
  bytes per backup. Downloading one to find out whether it is the one is
  the cost this path exists to avoid.
- **The download belongs to the deployment, not to the form.** The row
  records where the volume comes from (`s3://…/volumes/<container>`), and
  `prepare_engine` fetches it into `data_dir/fetched/<new container>`
  before the unpack. A form does not wait minutes on a bucket, a fetch
  that fails lands on the replica's row like every other deployment
  failure, and `fetch_dir` is convergent, so a retry does not pay for the
  bytes twice. `discard` removes the directory with the copy.
- **`base_for` grew the container filter** and lost nothing: it is one
  function over `(location, manifest)` pairs, used for the local root and
  for the destination, generic in the location because one is a path and
  the other is a bucket key.
- The two refusals are kept apart on purpose. "No backup was taken before
  that moment" means go back further; "none of them holds this database"
  means the backups are fine and this database was not in them — which is
  exactly the shape the `pg_hba.conf` fault above produced for five days
  on a real node.

**And the bug this uncovered.** `fetch` from a bucket took the *last
component* of each key, so every `volumes/<container>/base.tar.gz` in a
backup landed as one `base.tar.gz` at the top of the staging directory,
each overwriting the last, and the restore then found no `volumes/` at
all: **a node restored from a bucket came back with its database, its
manifest and none of its data**, reporting success the whole way. Nothing
failed anywhere — the flat files are the ones a node restore reads first.
`rsync -a` over SSH had always kept the tree; only the bucket path was
flat. The key's path below the prefix is what it lands under now, and a
key with `..` in it is refused rather than written — a download must not
be a way to write anywhere on the disk.

**What is still not there**: `restore --from` takes a local path only, so
naming *one specific* remote backup for one database is not possible —
the search picks the newest that can reach the moment. `restore-node
--from s3://…` names one and now fetches it correctly.

## MySQL

Asked for on 2026-10-15, and scoped by Jorge to **one primary and its
backups**: created from the console, sized from the ladder, TLS on its
own name, a connection string, the fixed address, a published port, a
nightly backup, and a restore into a copy. Read-only copies, copies on
another node and point-in-time recovery are refused with a sentence each,
and are the next phase.

### The promise at the top of this document

"A table of numbers and two strings" was half right. The numbers are a
table (`policies::mysql::tuning`) and most of what Postgres needed — the
volume, the ceiling, the address, the certificate, the published port,
the backup schedule — took the second engine without a change. What did
not was everything that talks to the engine itself, and each of these is
its own code:

| | Postgres | MySQL |
|---|---|---|
| who may connect | `pg_hba.conf`, `hostssl` | `require_secure_transport`, one flag |
| the node's own user | a role with `REPLICATION` | a user with the dump privileges, `CONNECTION_ADMIN`, and `REPLICATION SLAVE` / `BACKUP_ADMIN` for the replica phase |
| a renewed certificate | `SIGHUP` | `ALTER INSTANCE RELOAD TLS`, from a client container |
| a backup | `pg_basebackup -Ft -z` | `mysqldump \| gzip`, `dump.sql.gz` |
| a restore | unpacked before the server starts | loaded *by* the server's entrypoint, as an init script |
| the data directory | `pgdata` below the mount | `data` below the mount, passed as `--datadir` |

`Engine` carries the facts the rest of the tree asks for — image, port,
mount, the certificate's directory, the server's user, the backup's file,
the floor — so a page or a backup asks the row rather than naming
Postgres.

### The image

`docker.io/library/mysql:8.4`, the long-term release. There is no Alpine
variant: it is Oracle Linux 9, **222 MiB** compressed for arm64 against
Postgres's ~80. Its entrypoint is `docker-entrypoint.sh mysqld`, so
arguments appended to the command reach the server and the entrypoint
alike — and the entrypoint takes `datadir` from them, which is what lets
the data directory sit one level below the mount where the certificate
lives. It has `mysqldump` and `mysql`, so no client is in this binary,
which is what phase 5 above decided for Postgres.

### The ladder, measured

On the VM node, each rung under its own cgroup, with a million-row table
and every connection running a sort or a grouping at once from a client
container of its own (clients run *inside* the server's container are
charged to its ceiling — the first run did that and measured the clients):

| Ceiling | buffer pool | connections | peak, every connection busy |
|---|---|---|---|
| 128 MB | — | — | **killed during `--initialize`**, even with a 16 MB pool |
| 256 MB, stock settings | 128 MB | 151 | **killed 9 s after start** |
| 256 MB | 48 MB | 20 | 213 MB (83 %) |
| 512 MB | 192 MB | 40 | 396 MB (77 %) |
| 1 GB | 512 MB | 80 | 793 MB (77 %) |
| 2 GB | 1024 MB | 150 | not run: the VM has 2 GB |
| 4 GB | 2304 MB | 200 | not run |

So **256 MB is the floor**, for creating one, resizing one and restoring
one — a copy of a database with no ceiling used to be given 64 MB. The two
largest rungs are the same arithmetic — about 90 MB that does not move,
the pool, and two to three MB per busy connection — on a machine too small
to run them.

Four defaults would have broken a small ceiling with the pool tuned, and
each is an argument now:

- **`temptable_max_ram` is 1 GiB**, shared by every connection — four
  times the smallest ceiling. A sixteenth of the ceiling; past it a
  temporary table spills to disk.
- **`innodb_log_buffer_size` is 64 MiB**, a quarter of the smallest rung.
- **The pool is rounded up to the chunk, which is 128 MiB.** A 192 MB pool
  became 256, and a 48 MB one measured exactly like a 64 MB one until the
  chunk was set to 16 MB.
- **glibc's per-thread arenas.** Forty busy connections killed the
  256 MB rung with `MALLOC_ARENA_MAX` unset, and the same forty survived
  with it at 2.

`performance_schema` is off at every rung: it sizes itself from the
connection count and the table caches, which is memory no rung would be
choosing. The binary log is off too — thirty days of disk by default, and
nothing reads it until there are replicas or point-in-time recovery.

### TLS, and the two faults Postgres did not have

**A key the server cannot read does not stop it.** It starts *without*
TLS, and with secure transport required it then refuses every client:
`SSL is required but the server doesn't support it`. So the one-shot
`chown` that Postgres needed runs for MySQL too, by name — `mysql`,
resolved inside the image.

**A `SIGHUP` does not reread the certificate.** Measured: three
certificates written in turn, and the server served the second after a
hang-up. `ALTER INSTANCE RELOAD TLS` does, without a restart, and the
node's own user is granted `CONNECTION_ADMIN` for exactly that. Because a
reload can fail where a signal cannot, the renewal pass compares the store
against `tls/handed-over.crt` — what the server was last given — rather
than against the file it reads: a failed reload is then asked again a
quarter of an hour later instead of being forgotten until the next start.

### Backups are logical, and that was a change of plan

The question that scoped this named `CLONE LOCAL`, a physical copy built
into MySQL. It was not used. `CLONE LOCAL` writes on the *server's*
filesystem, into a directory the server's own user must be able to
create, from inside the container being backed up; `mysqldump` runs in a
client container on the host's network, writes into a mount, and fails
with an exit code — the shape `pg_basebackup` already has here, with its
traps already found. The dump is taken as the node's own user, never the
admin, for the reason the Postgres backup learned: the operator may change
the admin's password, and the backup would stop working that night.

`--set-gtid-purged=OFF`, because a restore loads into a server with a
history of its own. `--single-transaction`, so it is consistent for InnoDB
without locking. The pipeline runs under `pipefail`, so a dump that fails
halfway is a backup that failed rather than a short file with exit 0.

CLONE comes back with read-only copies, where seeding a replica from a
running server is what it is for — and the grants for it are already on
every MySQL this node makes.

### A restore is an init script

The image runs `/docker-entrypoint-initdb.d` once, on an empty data
directory, after it has made the users. So a restored copy gets
`020-wabot-restore.sh` there, which loads `/base/dump.sql.gz` into the
database the row names and then writes `.wabot-restored` into the data
directory. Measured on the VM: a table, a view and a procedure came back,
and a second start loaded nothing.

**The mark is the whole safety of it.** A load that fails stops the
entrypoint, but the data directory is already initialised, and the
entrypoint would start it as it is next time — a database holding part of
a backup. So the deploy path asks the volume: initialised and not marked
is thrown away and loaded again; marked is an ordinary primary, which
stops mounting the backup. That matters on its own: retention may delete
the backup a copy was restored from, and a mount of a directory that is
not there fails the deployment.

A restore reaches **the moment of a backup**. The form says so, the
"Going back" card says so instead of measuring an archive that does not
exist, and the row records no recovery target, because none was replayed.

### Refused, with a sentence

- A second copy: "a MySQL database runs as one copy". The one copy can
  be made on another node (see "A primary on another node"), and a
  database errand for a MySQL read-only copy is refused at the far end,
  for a node older than this one that could send one.
- A ceiling under 256 MB, when it is made and when it is resized.
- A database or user name MySQL already uses — `root`, `mysql`, `sys`,
  the two schemas and the node's own user — gets `db_` in front. User
  names stop at 32 characters, so identifiers do.

### What the node said

Walked on a fresh VM node on 2026-10-16, through the console with
scripting off (`scripts/vm_console.py`):

- **Made and started.** 128 MB refused with its sentence; 256 MB made,
  pulled, its key given to `mysql` by the one-shot, and serving in twenty
  seconds. `memory.max` 268435456, `memory.swap.max` 0. From inside the
  server: a 48 MB pool, 20 connections, 16 MB of TempTable, no
  performance schema, no binary log, secure transport required.
- **Who may connect.** `root` only on `localhost`; the node's user
  `REQUIRE SSL`; an unencrypted connection from the host refused with
  error 3159; the page's own string — `ssl-mode=VERIFY_IDENTITY` against
  `/etc/wabot/ca.crt` — answers over TLS 1.3.
- **Backed up** from the Backup tab's button: `dump.sql.gz` with the
  table, its rows, a view and a procedure; `doctor` reads "last good".
- **Restored** into a copy from the database's page: the rows, the view
  and the procedure answer in the copy, the volume carries the mark, the
  row records no target. A second deployment is an ordinary primary — no
  `/base` mount, no restore script. With a row written to the copy and
  the mark taken away, the next deployment threw the directory away and
  loaded the backup again: the row was gone.
- **Refused** through the console's own forms: a second copy, and 128 MB
  on the resources page, which offers 256 MB and up.

**And one thing was wrong, in the way only a node can show.** Renaming the
database reissued its certificate, the node wrote it and asked for a
reload, and MySQL answered `ERROR 3888: Failed to set up SSL … Invalid
certificates` — and went on serving the old one. With no authority named
it cannot check its own certificate; at start that is a warning in its
log (`MY-015011 … unable to get local issuer certificate`), at a reload it
is a refusal. The measurement before the node walk had used self-signed
certificates, which is why it never showed. `--ssl-ca` names the node's
authority and `--ssl-capath` the image's own roots, for a certificate a
public authority signed. After it, a rename was handed to the running
server on the same pid, and the pass at the node's start had already
retried the reload that failed — which is what recording "handed over"
apart from the file is for.

A Postgres database made on the same node with the form's defaults came
up as before: its key owned by the image's `postgres` (70), archiving on,
`verify-full` by name.

### Not run yet

- **A certificate a public authority signed**, reloaded. The VM has no
  public name; the roots it would be checked against are in the image.
- **The 2 GB and 4 GB rungs**, on a machine that has them.
- **A restore from a remote destination.** It is the Postgres path —
  `fetch_dir` into the copy's directory — with the dump in place of the
  tarballs, and has not been run for either engine's dump.
- **A large database.** The dump is single-threaded and the load is one
  client; how long either takes at gigabytes is unmeasured.

## Bringing a database here: `import`

Asked for to move a Ghost blog onto a node. A dump is taken where the
database is, copied to the node, and loaded with
`wabot-deploy import <project>/<database> --from dump.sql.gz` — as the
database's own admin, through a client container of the engine's image on
the host's network, the shape the backups already have.

- **Only into an empty database.** One loaded over another is two
  databases mixed into something that looks right, so the import counts
  tables first and refuses with the number. Postgres loads in one
  transaction (`--single-transaction`, `ON_ERROR_STOP`), so a failure
  keeps nothing; MySQL commits each table as it makes it, so a failure
  says the database now holds part of the dump and to make it again.
- **A definer becomes the admin.** Found on the VM node: Ghost 6 makes a
  view, `mysqldump` names the user that made it, and that user does not
  exist here — the load stopped at "you need the SUPER or SET_ANY_DEFINER
  privilege". Granting that would let the admin make objects that run as
  root, so the `DEFINER` clauses are dropped instead, anchored to the line
  starts `mysqldump` writes them at so a row that mentions one is left
  alone (`mysql::DEFINERS`, tested by running the `sed`).
- **The client speaks utf8mb4.** Also found on the node: with no locale,
  the `mysql` in the image talks `latin1`. A `mysqldump` dump says `SET
  NAMES utf8mb4` and was unaffected — the stored bytes of an accented
  title were compared on the old server and on the node, and match — but
  a dump that does not say its encoding would have had every accent
  encoded twice.

`import --volume <name>` is the other half of a move: an archive unpacked
into every copy of a service's volume on this node, with `tar`'s
`unpack_in`, which refuses an entry that would land outside it — `..` is
skipped and named, an absolute name is read as relative to the volume.

### An application that verifies the database

A database here refuses an unencrypted connection, and the node's
authority is mounted in every container at `/etc/wabot/ca.crt`. For a
Node.js application on `mysql2` — Ghost — four variables are enough:

```
NODE_EXTRA_CA_CERTS=/etc/wabot/ca.crt
database__connection__host=<database>
database__connection__ssl__rejectUnauthorized=true
database__connection__ssl__verifyIdentity=true
```

Measured inside Ghost's container with its own driver: by name with the
authority it connects; without the authority it is refused (`self-signed
certificate in certificate chain`); by address it is refused (the name is
not on the certificate). So the check is real, not only the encryption.

## A primary on another node

Asked for by Jorge on 2026-11-13, after `nubo-testing-db` sat at
"Waiting for that node" on node-l1. Its primary had been moved there from
the placement form, and three things were true at once: the dispatcher
returned at its first line for any database whose primary was not here,
the collector refused an errand for the primary's slot, and the form
offered a node for that row anyway. The copy here stopped and nothing
started there.

Three decisions, his:

- **The node is chosen when it is made, and fixed.** The new-database
  form has a "Runs on" select listing the nodes that granted `store`.
  After that the primary's row on the placement form names its node and
  offers no other, and the POST refuses a move in either direction.
  Moving a primary that holds data is a switchover — a standby caught up,
  writes stopped, the standby promoted — and none of that exists.
- **Both engines.** A MySQL database is still one copy, but that copy can
  be on any node that keeps data.
- **Reached by name from every node of the project** since 2026-11-20.
  It used to be only from the node running the primary, because
  `/etc/hosts` listed the copies a node holds. A name with no copy here
  now resolves to a stand-in, and the node carries the connection to the
  door of the node that has the copy (`docs/network.md`, "A project's
  names reach the nodes it runs on"). The copy sees it arrive from its
  bridge's gateway, which `pg_hba` already admits. `orders-ro` with no
  standby anywhere falls back to the primary, as it does at home.

### How it travels

The errand that used to be `Standby` is `Database` now, and says three
things it did not:

- `slots` may include the primary's. A node told it holds the primary
  makes a database that follows nobody, and is refused if it is also
  given somebody to follow.
- `primary` is empty for that node. A standby sent with an empty
  `primary` is refused rather than started, because a standby told to
  follow nowhere comes up as a primary of its own.
- `replication_from` is who the primary's `pg_hba` admits: the overlay
  `/32` of every node holding a standby. The holder has none of the
  owner's rows to work it out from, so it keeps what it was told
  (`database.replication_from`, migration 0067). `NULL` means derive it,
  which is what every database this node owns does.

The order is the one "The ordering problem" describes, with the primary
first. The holder is told at once, because starting a primary needs no
address. Its standbys need its overlay port, which exists only once it
has deployed there and said so on a report, so they are told nothing
until then. `Deployer::primary_reported` is what that report calls: it
dispatches again, and hands back a standby **on the owner** that refused
to start for want of somewhere to follow, so it is deployed. `watch`
would not start it, because a deployment that failed is not one that
restarts.

### The name, the port and the certificate stay the owner's

Asked for by Jorge the same day: whatever works on a database whose
primary runs on the owner has to work on one whose primary runs
elsewhere. All three settings stay on the owner's page and in the owner's
rows, as before. What changed is that each one now reaches the machine
running the primary, by whichever route fits it:

- **The name.** The owner computes it, chosen or derived, and sends it as
  `name`. The holder keeps it as `database.owner_name`, and
  `qualified_name` reads it after a chosen hostname and before the
  derivation. That puts it into `/etc/hosts` and the certificate from one
  place. `qualified_domain` alone could only rebuild the derived name,
  because a chosen one lives on the owner's port row and that row never
  travels.
- **The certificate.** The owner decides it, as it does for a primary of
  its own: ordered from an authority, read from a file, or signed by its
  own authority (`deploy::database_certificate`, the one function all
  three callers use). It travels as a `Certificate` errand with
  `database: true`, which `store` admits rather than `edge`. The holder
  keeps it only for a database that node placed there, under the name it
  computes itself, as `Source::Received`, which is never reissued. So the
  issuer and the expiry on the owner's page are the ones a client meets,
  and `/ca.crt` on the owner is the authority that verifies it. It is its
  own errand because every database errand redeploys the copy, while a
  renewal reaches a running server as a signal, the way it does at home.
- **Trusting it from inside.** A container placed by another node gets
  that node's authority in `/etc/wabot/ca.crt` beside the holder's own
  (`authorities_for`). Both authorities are called `wabot-deploy local
  CA`, and OpenSSL picks an issuer by name: until 2026-11-20,
  `verify-full` from such a container failed with `SSL error: EVP lib`
  against whichever database the second authority had signed. Leaves now
  name the key that signed them (`docs/architecture.md` §10.22). `write_hosts` rewrites the file wherever a
  deployment already put one, so a container started before the database
  arrived trusts it without a redeploy. And a certificate kept from its
  owner runs the hosts pass before the renewal pass, so the authority is
  in place before the server presents what it signed.
- **The published port.** It is opened on the owner, because the name
  resolves there, and node-l1 has no public address at all. The number is
  the one the owner allocates for any published database. Every
  connection is carried over the overlay to the port the holder binds for
  its copies (`deploy::forwards`). That is a listener in this process
  rather than a DNAT rule, so it leaves with the process, and what it
  copies is TLS the server negotiates end to end. The holder is told
  `published`, so its `pg_hba` admits clients from outside the project:
  they arrive from the owner's overlay address. MySQL's users are `'%'`
  and need nothing.
- **A standby no longer gets the published port.** `published_ports`
  mapped it onto every copy here. A standby took writes it refuses, and
  with the primary elsewhere a standby on the owner would have answered
  on the forwarded port ahead of the forward.

The `databases-elsewhere` loop in `serve` runs every ten seconds. It
converges the forwards and dispatches every database whose primary is
elsewhere again. That is what carries a renewal, a rename or a toggled
publication, and `queue_if_changed` makes a pass that changes nothing
free. A rename or a toggled publication changes the database errand, so
the holder redeploys the copy. Publishing restarts a primary at home too,
because the port mapping is on its container.

### What stays the holder's

**Backups and the log.** The holder archives the log and takes the
backups, and a backup run there includes it. The owner's page puts a
sentence in place of the window and the restore form, and the restore
command refuses with the same sentence. On the holder, where the copy is
a local replica, both work as they do for any database.

### Between two machines

Ran between the two VMs on 2026-11-20 (`docs/network.md`, "A project's
names reach the nodes it runs on"):
- a primary created on a remote node, from the owner's form;
- a certificate signed by the owner, presented by the holder and verified
  by a service the owner placed there. It failed until leaves named their
  authority's key (`docs/architecture.md` §10.22);
- a service on the owner reaching that primary by name.

Not run yet:
- its `pg_hba` admitting a standby on a third node;
- the owner's own standby starting on the report;
- the forward of a published port over the overlay.

The 512 MB VMs hold one 128 MB Postgres each beside a service, which is
why the standbys were left out. `nubo-testing-db`
should come up once node-0 and node-l1 both run this. Its row already
names node-l1, and the data directory left on node-0 is an orphan, from a
database that was empty.

## Valkey

Asked for on 2026-11-16 as "Redis or Valkey", decided by Jorge the same
day, and built the same day: phases 1 to 6 ran on the VM node, and phase
7 ran between node-0 and node-l1 on v0.37.0. The decisions are his. Where
the measurements changed the plan, this section says what the plan was
and why it is not that any more.

### Why Valkey and not Redis

This platform makes databases **for tenants**, and that is the use Redis's
licences police. 7.4 to 7.x are RSALv2 or SSPLv1 only: the first forbids
offering it to third parties as a service, and the second would ask for
the source of the whole platform. 8.0 added AGPLv3 as a third choice,
which running the official image unmodified satisfies, but it is a
licence many adopters' lawyers refuse, and it would be inherited by
anybody running this. Valkey is BSD-3 and needs no reading.

Their clients cannot tell the two apart: both speak RESP2 and RESP3, and
the protocol and the configuration are the 7.2 fork's. So Redis is not
a second engine waiting to happen. If anybody ever needs it, it is an
image line, and the licence becomes the choice of whoever picks it.

### Scope: one primary and its backups

The same scope as MySQL's first phase: made from the console, sized from
the ladder, TLS on its own name, a connection string, the fixed address,
a published port, a nightly backup, a restore into a copy, and `import`.
A read-only copy is refused with a sentence, on the form and by the node
that would hold it (`Engine::has_standbys`), even though `replicaof`
would make Valkey the easiest of the three engines to replicate.

"Runs on" is offered, as for the other two: the one copy can be made on
another node that granted `store`, chosen when it is made, fixed after,
and reached by name from every node of the project, through a stand-in
where there is no copy. **A cache needs `store` too.**
It writes nothing to disk, but sessions and tokens are somebody's data
held in memory, which is exactly what `store` asks a node to agree to.

**A node too old to know the engine is refused, not hidden.** It would
parse the row as `Engine::Unknown`, refuse it, and the database would
wait for that node for ever. `errand::VALKEY_SINCE` is `0.37.0`, and
`CreateDatabase` refuses a node reporting less, or nothing, with a
sentence naming its version. The plan said the select would leave such a
node out. It is one select for all three engines, and filtering it per
engine would need a select per engine; a refusal that names the version
was the cheaper truth. The errand carries the mode, and an owner older
than modes sends none, which the holder reads as a store.

### Two modes, chosen when it is made and never changed

| | cache | store |
|---|---|---|
| volume | none | `/data` |
| persistence | none (`save ""`, `appendonly no`) | AOF `everysec`, no snapshots |
| when full | `allkeys-lru`: the least used key goes | `noeviction`: the write is refused |
| backups, restore, `import` | none; the page says a restart empties it | nightly, into a copy, into an empty one |
| for | anything that can be rebuilt | queues (BullMQ, Sidekiq, Celery), sessions that must survive |

**A queue needs the store.** In the cache mode it loses jobs on every
restart, and evicts them when memory fills. AOF `everysec` loses at most
a second if the node dies.

**A store takes no snapshots either** (`save ""`). The plan had AOF and
RDB snapshots. The AOF already holds everything, its base is an RDB, and
every snapshot is one more fork under a ceiling that has to leave room
for each fork — the ladder below is that room.

**The mode is fixed** because one of its two changes destroys data.
Valkey loads any `dump.rdb` it finds at start, whatever its persistence
settings say, so turning a store into a cache would mean deleting the
disk from a setting. To change the mode, somebody makes another one. The
page says which mode a Valkey is in and offers no change. A row older
than modes, or one with a mode this node does not know, is a store:
reading it as something that may lose data is the wrong way to be wrong.

Both, measured on the VM node at 64 MB, filled past what they hold:

- The **cache** took 60 MB of writes into 36 MB, dropped 25,347 keys and
  stayed at 36 MB. The cgroup recorded no `high`, `max` or `oom` event,
  and its directory holds the certificate and nothing else.
- The **store** took 30 MB into 19 MB, refused 20,903 of the writes with
  Valkey's own `OOM command not allowed`, evicted nothing, and kept all
  14,098 keys across a restart.

**A cache still mounts a directory.** Its certificate is written where a
volume would be, and with no volume row nothing else mounts it, so a
server told to read `/data/tls/server.key` would not start. It is
mounted for that alone.

### The image and the version

`docker.io/valkey/valkey:9.1-alpine`, and `9.1` only. It is the first
release that reloads its TLS certificate by itself
(`tls-auto-reload-interval 60`), so the node writes a renewed one and
does not signal: a hang-up does nothing to it. 8.x would mean building
the reload by hand, as MySQL needed.

The image declares `VALKEY_VERSION=9.1.3` — the release, where a row
keeps the series. `other_version_in` takes `9.1.x` as `9.1` and
`9.10.0` as something else.

**A custom image is offered, but only one derived from Valkey**, with
`valkey-bundle` (JSON, Bloom, search) as the case it is for. An image
that declares `REDIS_VERSION` and no `VALKEY_VERSION` is refused at
deployment with a sentence on the page, measured with
`redis:8-alpine`: the node runs `valkey-cli` against it, which a Redis
image does not carry, and the licence is the one this section turned
down.

### Who may connect

**TLS always**, as for Postgres and MySQL: `port 0`, `tls-port 6379`, and
the connection string is `rediss://`. A plaintext port inside the
project was considered and not taken: projects were not isolated then
(`FORWARD` accepted everything), so a password sent in the clear on the
bridge was readable from another tenant's container. They are now
(`docs/architecture.md` §10.20), and TLS stays, because a rule the kernel
lost is a password on the wire again. Measured: a
plaintext client is reset, and a client verifying against the node's
authority by the long name gets `PONG`.

Three settings were traps, each for a reason the other engines already
taught:

- **`tls-auth-clients` defaults to `yes`, which demands a client
  certificate** from every client. It is `no`: the password is the
  credential, and TLS gives the encryption and the server's identity.
- **`tls-ca-cert-file` is not set.** The plan named the node's authority
  there, because MySQL with none could not verify its own certificate
  and refused a reload over it. Valkey without it starts, serves and
  reloads, so it is one file fewer that can be missing.
- **A key the server cannot read.** The one-shot `chown` runs by name for
  `valkey`, resolved inside the image, and the image's entrypoint gives
  everything under `/data` to `valkey` before it drops root.

**The application's user has a name**, derived from the slug the way
`engine.identifier` derives the others, with `db_` in front of a slug
that is `default` or the node's own user. The `default` user is written
out as off, because an `aclfile` that leaves it out gets it back with no
password and every command. Measured: no user and `default` are both
refused. The connection string says the user:
`rediss://<user>:<password>@<name>:6379/0`. It names no authority file,
because no `rediss://` parameter is read by every client; the
certificate card says where the file is.

**It can do everything except administer the server:** `+@all -@admin
+config|get ~* &*`. That is every data command, `FLUSHDB`, `KEYS`,
`INFO`, pub/sub and scripts. `CONFIG GET` is given back because
libraries read the eviction policy (BullMQ warns when it is not
`noeviction`). Measured: `CONFIG SET` and `ACL LIST` are refused with
`NOPERM`, and `CONFIG GET maxmemory` answers. `&*` is spelled out because
the default for channels is now to grant none.

**The node's own user** has only what the backup and the import's count
need: `+auth +hello +ping +info +sync +psync +replconf`, no keys and no
channels. The operator may change the application's password, and that
night's backup must not fail for it.

**Passwords never go on the command line.** The host's `ps` reads every
container process's arguments. The users go in an `aclfile` with their
passwords as SHA-256, the settings in a config file, both written by the
node and mounted read-only at `/etc/wabot`. Valkey refuses `user` lines
in the config file when an `aclfile` is set, so the users are in exactly
one of the two. `valkey-cli` reads the node's password from
`REDISCLI_AUTH`.

**`maxclients` is 992**, not Valkey's 10,000. A container gets 1,024
open files and Valkey keeps 32 for itself; asked for 10,000, it cut
itself to 992 at start with a warning that it could not raise the limit.
The config now says what the server will do.

### The ladder, measured

**64 MB is the floor for both modes**, which needed one thing the plan
did not have: `memory.high`.

Without it, a store at 64 MB taking a burst of writes was killed, and
so, in some runs, was one at 128 MB. `maxmemory` was not the problem:
the kill came with 36 MB of the 64 in **dirty AOF pages that nothing had
started writing back**. Page cache is charged to the cgroup, dirty pages
cannot be dropped until they are written, and with swap off the kernel
reached the ceiling before writeback reached the disk.

With `memory.high` 16 MB under the ceiling, the kernel throttles the
writer and reclaims there instead. The same burst, with a backup
(`valkey-cli --rdb`) in the middle of it, client in a container of its
own:

| rung | holds as a store | peak | holds as a cache | peak |
|---|---|---|---|---|
| 64 MB | 19 MB | 48–49 MB, seven runs | 36 MB | 40–45 MB |
| 128 MB | 44 MB | 112–114 MB, four runs | 84 MB | 89–94 MB |
| 256 MB | 96 MB | 236 MB | 180 MB | 192 MB |
| 512 MB | 198 MB | 460 MB | 372 MB | 388 MB |
| 1 GB | 403 MB | 739 MB | 756 MB | 782 MB |

No kill, every backup exited 0, every server was still running. 2 and
4 GB are not measured: the VM has 2 GB. Their numbers are the same
arithmetic, and the arithmetic is what the table above agrees with.

`policies::valkey` says it: of the ceiling less 16 MB, a store holds two
fifths and a cache three quarters. **Two fifths** because the AOF
rewrite and the backup both fork, and a fork under writes copies nearly
every page it holds. **Three quarters** because a cache never forks.
`memory.high` is written on the container through the spec's `unified`
block (`ContainerRequest::memory_high`), which is cgroup v2 only — and
`preflight` refuses to install without it. The form shows what each
rung holds in each mode, because the number in the selector is the
ceiling and not that.

### `vm.overcommit_memory`

**`install` sets it to 1**: it writes `/etc/sysctl.d/90-wabot-deploy.conf`,
applies it, and asks the kernel and the file rather than the ledger
whether it is already done. It refuses under `cfg!(test)`. With 0, the
kernel's default, the backup's fork can fail with `ENOMEM` on a node
with little free memory and no swap, and that night has no backup. It
is a setting for the whole machine, which is acceptable because the
machine is wabot-deploy's. The cgroup's ceiling is what bounds a
container, and this does not change it.

**It is not a ledger step.** It was one, and the VM showed what that
does: `doctor` printed `kernel pending — run install` as a problem on a
node that had simply been updated, which is every node, since the
updater never runs `install`. So `install` does it on every run, prints
what it did, and carries on if it cannot. `doctor` prints what
`/proc/sys/vm/overcommit_memory` says, with the cost and the command
when it is not 1, and does not count it: it matters only to a Valkey
store. Measured on the VM: set to 0, `install` wrote both and said so;
run again, it said it was already 1.

### Backups, restore and `import`

**A backup** is `valkey-cli --tls --rdb` from a one-shot container of the
same image on the host's network, as the node's user, written into a
mount and judged by its exit code — the shape `pg_basebackup` and
`mysqldump` already have. Not gzipped: an RDB is already compressed.
5,001 small keys made 101 kB. The server's log says `Killing running
RDB child` afterwards: the transfer is diskless, the client hangs up the
moment it has the whole payload, and the server kills the child that
sent it. A restore from that dump loaded every key.

**A cache is skipped** with a line saying so, rather than counted as a
backup that failed. A restore of a cache is refused before any backup
is looked for.

**A restore cannot just put `dump.rdb` in place.** Measured: Valkey with
`appendonly yes` and only a `dump.rdb` ignores the dump and starts empty.
So the node makes an AOF out of it: the dump becomes
`appendonlydir/appendonly.aof.1.base.rdb` beside a one-line manifest,
built in `appendonlydir.new` and renamed over whatever was there. A
deployment that finds the manifest does not seed again, which is also
how `prepare_engine` knows the copy is a primary now. Measured on the
VM: the copy loaded 5,001 keys from its base, and a key written after
the restore survived the next deployment. The seeded files are made
`0600` in a `0700` directory, because a copy keeps its source's mode
and a backup's dump is readable by anyone on the machine.

**`import`**: `wabot-deploy import <valkey> --from dump.rdb`, **only into
an empty one** — every numbered database, from `INFO keyspace` as the
node's user — and refused for a cache. It does not load anything. It
reads the file's header, refuses a format newer than 11 or a file that
is not an RDB, counts the keys of the running server, and leaves the
file in the volume as `.wabot-import.rdb`, written under another name
and renamed. The next deployment seeds the AOF from it, exactly as a
restore does, and removes it. It says so: `placed: deploy shop/imported
again and it starts from the dump`. Measured: a Redis 8.10 RDB says
format 15, and Valkey 9.1 stops on it with `Can't handle RDB format
version 15` — Redis 7.4 moved to 12, so a dump from Redis 7.2 or
earlier, or from Valkey, is what loads.

### Refused, with a sentence

Asked of the VM node and answered with its sentence:

- An image that is Redis.
- `import` into a Valkey that holds keys, into a cache, of an RDB
  format Valkey does not read, or of a file that is not an RDB.

Stated by a test, and not yet asked of a node:

- A second copy.
- A cache made with anything but Valkey.
- A restore of a cache.

A ceiling under the floor cannot be asked for: 64 MB is the smallest
rung.
- A node in "Runs on" too old to know the engine.

### Phases

1. **The engine on paper.** Done: `Engine::Valkey`, `Kind::Valkey`,
   `Mode`, migration 0071, and `policies::valkey`, whose tests state each
   trap above as a claim.
2. **`install` and `doctor`** for `vm.overcommit_memory`. Done, and not
   as a ledger step.
3. **A store on the VM.** Done: made from the form with scripting off,
   reached over TLS by name with the node's authority, refused in the
   clear and without the user, the ladder measured.
4. **A cache on the VM.** Done: the same, with nothing on disk and no
   backup.
5. **Backup and restore.** Done, with the AOF question answered: it has
   to be seeded.
6. **`import`.** Done, with the Redis-format question answered: 7.4 and
   later are refused.
7. **"Runs on"** and its version gate. Ran on v0.37.0, 2026-11-16: a
   store made on node-0 with its one copy on node-l1 runs there with its
   own `/data`, restarted and loaded its AOF from it, and node-0's page
   shows the copy, its state and its log as read from node-l1. Not yet
   seen there: a key surviving a restart (it held none), a client by
   name, or node-l1 taking its backup.

Every sentence the form and the page add has its Spanish. "Valkey" is a
product name and is not translated.

### Not measured on a node

A certificate handed to a running server was, on node-l1: two minutes
after a restart the files changed under it, and its log says `TLS
materials changed, reloading in background` and, a second later,
`reloaded successfully`, with no signal and no restart from the node.

- **A resize.** The VM had promised all its memory to the services of
  other projects, and the node refused 128 MB with its usual sentence.
  The numbers a resize writes are the ones the table above measured,
  and the path is every engine's.
- **2 and 4 GB.**

### Not decided yet

- Changing the application's password from the console.
- Read-only copies, and the failover they make possible.
- Whether `allkeys-lru` should ever be `allkeys-lfu`, or a choice.
