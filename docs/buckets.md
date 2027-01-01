# Buckets

Object storage with the S3 protocol, made from the console the way a
database is: a service with a name, a volume and a ceiling, whose image,
configuration and credentials the node writes.

## What it is for

An application that stores files — uploads, generated reports, a
static site, a backup it takes of itself — needs somewhere that is not
its own container, whose filesystem a deployment replaces. Today it has
two answers on this platform and neither is one: a volume, which pins
the service to one node and speaks no protocol a library knows, or an
account with somebody else's object store.

S3 is the protocol every library already speaks. A bucket here is
reached with the client the application already has, by changing an
endpoint and two keys.

## What was decided, with Jorge

Asked for on 2026-11-16, and decided the same day.

- **An engine in a container, managed like the databases.** Not in the
  binary: an S3 server inside wabot-deploy was offered first and turned
  down, because storing tenants' objects is not this program's job any
  more than running their Postgres is. The node runs the engine, writes
  its configuration and converges it to the rows; the engine stores.
- **Garage.** See "Why Garage" for what else was looked at.
- **An endpoint per store.** A store is a service with its own HTTPS
  name, its domain, chosen when it is made and fixed afterwards.
- **Each bucket is a subdomain of it** (2026-11-17): "tan fácil como en
  AWS y completamente compatible". A bucket answers at
  `<bucket>.<domain>`, which is what a client builds unless told
  otherwise, and the form says so, shows the whole name, and checks that
  it reaches the node before the bucket exists. The path keeps working.
- **One key, one bucket.** A key opens a single bucket, to read and
  write or only to read. Revoking one touches nothing else. A service of
  the project is given one of its own by a connection, which nobody is
  shown ([`connections.md`](connections.md), 2026-12-31); every other
  key is made by a person here.
- **The first version has** objects, listings, multipart uploads, batch
  delete and copy — what any client does without being asked — and
  also presigned URLs, CORS, public read and expiry. One copy, on the
  node that owns it, with a nightly backup.
- **The licence is accepted** (see "The licence"). If an adopter cannot
  run AGPL software, the answer is that their nodes do not run it — a
  switch — not that it is hidden from them.
- **The switch is off by default.** Nobody runs AGPL software without
  having decided to.
- **Every bucket has a maximum size**, and a store's buckets add up to
  no more than its disk ceiling.
- **A bucket is deleted only when it is empty.**
- **The region is `wabot`** (2026-11-17), not `us-east-1` — see
  "Addressing".
- **Signature version 2 is not supported**, and is refused with
  Amazon's own sentence rather than read as no signature.

## Why Garage

What was compared on 2026-11-16, for a node with one core and 1 GB:

| | Licence | At rest | Why not |
|---|---|---|---|
| **Garage** 2.5 | AGPLv3 | ~50 MB reported | — |
| MinIO | AGPLv3 | — | Images and binaries stopped in October 2025, maintenance mode in December, repository archived in 2026. |
| RustFS 1.0 | Apache-2.0 | 90–250 MB idle | Grows under load and does not give it back, and nothing bounds it: no setting to tell it a number ([#1637](https://github.com/rustfs/rustfs/issues/1637) asked and was closed). A single drive with 4,700 objects was killed at 1 GiB and at 1.5 GiB after listing, copying and deleting ([#9145](https://github.com/rustfs/rustfs/issues/9145), open). Under a ceiling that is a store the kernel kills mid-upload. |
| SeaweedFS | Apache-2.0 | ~250–300 MB | Master, volume server, filer and gateway in one process: the floor would be half of a small node. |
| versitygw | Apache-2.0 | small | Its flat-file accounts are documented as for testing, it has no quotas, and expiry was not found. |
| s3s, in a program of our own | ours | ours | The protocol is the crate's; storage, listings, multipart, CORS, expiry and every client's quirks would be ours to find one at a time. Kept as the way out if the licence ever has to change — see "The licence". |

**Garage covers each decision above one to one**: permissions per key
and bucket (read, write, owner), presigned URLs, CORS, lifecycle with
`Expiration` and `AbortIncompleteMultipartUpload` — exactly what expiry
asks for — website access for public reads, quotas per bucket, and an
admin API to drive all of it. It has no versioning and no object lock,
and answers 501 to what it does not implement.

**And it has settings to measure a ladder against**, which is what made
RustFS impossible: `block_ram_buffer_max` (256 MiB by default; when full
it slows the client instead of holding more), `block_size` (1 MiB) and
`block_max_concurrent_writes_per_request` (3). None is a hard cap — the
first does not count per-request buffers — so the ceiling still has to
be measured, as Valkey's was.

## The licence

AGPLv3, and what that does and does not ask of this project:

- **wabot-deploy stays ours.** Garage runs in its own container and the
  node talks to it over HTTP — the S3 API and the admin API. Two
  programs talking over a socket are two works.
- **We do not distribute it.** The node pulls `dxflrs/garage` from
  Docker Hub when it deploys, as it pulls `postgres` and `valkey`.
- **Offering it to tenants, and charging for it, is allowed.** That is
  what Redis 7.4's licences forbade.
- **A patched Garage would have to be offered in source** to whoever
  reaches it over the network — the tenants. Publishing the fork is the
  whole of it, and nothing here patches it.
- **Some companies refuse any AGPL**, without reading further. That is
  the reason `docs/databases.md` gives for Valkey over Redis 8, and it
  was decisive there because Valkey cost nothing. Here nothing permissive
  weighs the same.

So two things are built for the day an adopter cannot run it:

- **A switch per node** (see "Off until turned on"). A node with it off
  never pulls the image and never offers the form.
- **The engine behind a narrow edge.** Everything outside `policies::garage`
  and the convergence talks about stores, buckets and keys, never about
  Garage, so a permissive engine — s3s in a program of our own — could
  replace it without the console, the rows or the routes noticing.

The licence notice is never hidden. `doctor` and the switch name it.

## A store is a service, and the difference is a row

`service` and `replica` already carry deploying, reconciling, restarts,
logs, the ceiling, the volume and the backup machinery. A store reuses
all of it:

- `service.kind` is `garage`.
- An `object_store` row holds what only the engine has: its version, the
  secret Garage's RPC wants, and the admin token — the only credential the
  node holds for it.
- `bucket` rows are the buckets, `bucket_key` rows the keys, each
  belonging to one bucket.

**Unlike a database, TLS is at the edge.** `docs/naming.md` put TLS in
the server because Postgres speaks its own protocol on a socket. S3 is
HTTP, and the edge already terminates TLS for HTTP, checks the allowlist
and proxies — `edge/proxy.rs` keeps the `Host` (an HTTP/2 authority
included), and streams the body without holding it, which is what a
SigV4 signature needs. So the store's name is a port row with a
hostname, routed to Garage's S3 port, like any container's.

**`is_managed()` has been answering "is a database".** About twenty-five
places ask it, and for most of them the honest question was whether the
service has a `database` row: `deploy/routing.rs` drops the HTTP route
of everything managed, which is right for Postgres and is exactly the
route a store needs. Phase 2 reads each of them and asks the question it
meant by name — the node writes this service's image, or this service is
a database — so a store is neither treated as Postgres nor left out by a
check that never thought of it.

## The rows are the truth, and Garage is derived

The same rule as `pg_hba.conf` and Valkey's `aclfile`: what the node
writes is rebuilt from the rows on every deployment, so it converges
rather than remembers.

**The configuration** is `garage.toml`, written into the config
directory and mounted read-only. The command is the image's binary with
`-c` naming it, and `server --single-node`, which lays out a one-node
cluster without the layout dance. The secrets are files beside it
(`rpc_secret_file`, `admin_token_file`), never the environment and never
the command line: `ctr containers info` prints both.

**Garage's own state is driven through its admin API**, on the
container's address and port 3903, from the node and never through the
edge. After every deployment, and after every change from the console:

1. Each bucket row exists, with its name as the global alias
   (`CreateBucket`), and a public one with its public name as a second
   alias (`AddBucketAlias`, `RemoveBucketAlias`).
2. Each key row exists in Garage. A key is minted by Garage
   (`CreateKey`) and the node keeps what it returns. **`ImportKey` is
   only for giving a key back** to a store that lost it — a restore, a
   volume rebuilt — which is the use Garage's own specification limits
   it to; it says not to use it to choose identifiers.
3. Each key has exactly its permissions on its bucket (`AllowBucketKey`,
   `DenyBucketKey`), and **any key Garage holds that no row names is
   deleted** (`DeleteKey`). A store's keys are the rows', and a key the
   console revoked must stop working whether or not the deployment that
   revoked it finished.
4. Quotas, website access, CORS and expiry per bucket, in one
   `UpdateBucket`. The first version of this plan said CORS and expiry
   were S3 calls only, signed with a key of the node's that was owner on
   every bucket; the v2 admin API takes `corsRules` and `lifecycleRules`
   directly, so that key was never made. Measured on the VM: an
   `UpdateBucket` with both, read back by `GetBucketInfo` exactly as
   sent, and enforced at the edge — a preflight from a listed origin and
   from a `https://*.` one answered, one from elsewhere refused.

**A tenant's key is never owner.** An owner can change CORS and
lifecycle through the API, and the next deployment would overwrite what
it wrote: two writers of one setting is the drift every derived thing in
this project has been rebuilt to avoid. Configuration is the console's.

**A key must work the moment its page says so.** Creating one runs the
convergence on the running store in the same request, and the page
reports what Garage answered, not what the row says.

## Addressing

- **The endpoint is the store's domain**, derived as any service's —
  `<store>.<project>.<node's domain>` — or typed, with its certificate
  chosen by `edge::policy` as every name's is. It is fixed once the store
  exists: every bucket's name hangs from it.
- **Each bucket at its own name**, `<bucket>.<domain>`, with a route
  and a certificate of its own: a port row on 3900 per bucket, made with
  the bucket and deleted with it. Garage is told the domain as
  `root_domain` on both doors, so it finds the bucket from the `Host`.
  **The path works too**, `https://<domain>/<bucket>/<key>`, and that is
  what aws-cli and boto3 build when given an endpoint; the JavaScript
  SDK builds the name. Nothing on the page asks for either.
- **A name is checked before the bucket exists.** `stores::bucket_name`
  asks DNS whether `<bucket>.<domain>` reaches a node that can answer
  for it, as every hostname form does, and refuses with the record to
  add — one `*.<domain>` covers every bucket of the store. A certificate
  is never ordered for a name that does not point here. A wildcard
  certificate would need DNS-01, whose path has not run against a real
  authority (`docs/dns.md`, phase 7), so each bucket is its own HTTP-01
  name.
- **The region is `wabot`.** It was `us-east-1`, so a client never told
  a region would sign for the right one. That bought a trap: in
  `us-east-1` boto3 presigns with signature version 2, which Amazon still
  takes there — for every bucket, whatever its age — and Garage does not.
  The URL worked on Amazon and failed here. In a region boto3 does not
  know it signs with version 4. Garage refuses a signature for another
  region and names its own in the answer; **aws-cli and boto3 sign again
  for it by themselves** (measured: a 400, then the same request for
  `wabot`), and any other client, or a presigned URL, is refused at once.
- **Signature version 2 is refused at the edge**, with Amazon's own 400
  `InvalidRequest`, "The authorization mechanism you have provided is not
  supported. Please use AWS4-HMAC-SHA256." Garage read it as no signature
  and said it does not support anonymous access, which sent somebody to
  look at their key. Accepting it was considered — verifying HMAC-SHA1
  with the key's secret and signing again for Garage — and declined.
- **A bucket name** is S3's rule with one thing taken away: 3 to 63
  characters, lowercase letters, digits and hyphens, starting and ending
  with a letter or digit. **No dots**: a dotted name is not a single
  label under the store's domain, and a certificate for one name would
  not cover it. Unique within the store, not the node — the store is the
  namespace, which is what an endpoint per store bought.
- **A bucket made before names** (0.38.0) has none: it is reached by its
  path. So is a bucket of a restored copy whose name does not point at
  the node; one that does is named when the copy adopts it.

## Public read

**One name, as on Amazon.** A public bucket is read without a signature
at its own name, `<bucket>.<domain>`, where signed requests keep going to
the API. Garage serves anonymous reads only on its website port, 3902, so
the edge chooses: a store's names are `Upstream::S3` routes carrying the
API's upstreams and, for a public bucket, the website's, and
`policies::s3` reads the request — a signature in the header or the
query is the API's, an unsigned GET or HEAD of a public bucket is a
public read, and anything else unsigned (a write, a preflight) goes to
the API, which refuses or answers it as Amazon does. Garage finds the
bucket from the name with the same `root_domain`.

What it does not do, and the page says so: list. The website endpoint
answers objects, not directories, and serves `index.html` for a path
that ends in `/`.

**A name of its own beside that is optional** — `cdn.example.com`, the
way a CDN's name is put in front of a bucket. It is a port row on 3902
and an alias of the bucket in Garage, so it has to pass Garage's rule
for a bucket's name: at most 63 characters, and refused with a sentence
when it would not. It serves objects and nothing else: no S3 client
reaches a bucket there, on Amazon either. Migration 0073 lets several
named ports share a container port, which is what makes room for it.

Public is a fact of its own since migration 0076 (`bucket.public`);
before it, a bucket was public exactly when it had that name. An edge on
another node is told the public half with the name (`Edge::s3_public`);
one older than 0.39.0 sends every request to the API, where a signed one
works and a public read is refused.

Measured on the VM through the edge (2026-11-17): an object read with no
signature at the bucket's own name, a HEAD, a listing answered 404, an
unsigned write refused, a signed listing at the same name still the
API's, the store's own name still asking for a signature; a second name
serving the same object; and after "Make private" both refusing.

Turning public read off takes the second name away and then the row, in
that order. The allowlist applies to every name.

## CORS

Per bucket, one rule: the origins somebody lists, one per line;
`GET`, `HEAD`, `PUT`, `POST` and `DELETE`; any header; `ETag` exposed, so
a browser uploading in parts can complete. `*` is allowed and the form
says what it means. Without it, a page that uploads with a presigned URL
fails in the browser and works in `curl`, which is the report this
exists to prevent.

## Expiry

Per bucket, two numbers, both optional: delete objects after N days, and
abort an upload that was never completed after N days. **The second is
on by default, at seven days**: an abandoned multipart upload holds disk
and appears in no listing, so without it a store fills with what nobody
can see.

Garage's lifecycle worker runs once a day, at midnight UTC. The page says
"within a day of", not "at".

## Sizes

**Memory is measured, not chosen**, on the VM node under each rung, the
way Valkey's ladder was. What phase 2 has to answer:

- Where `block_ram_buffer_max` goes under each ceiling. Its default,
  256 MiB, is more than four of the rungs.
- Whether writes need `memory.high`. Block writes are page cache, charged
  to the cgroup, and dirty pages nothing has started writing back are
  what killed a 64 MB Valkey store. That lesson is exactly this case.
- SQLite or LMDB for the metadata. SQLite in WAL mode survives being
  killed, which a container under a ceiling sometimes is; LMDB is what
  Garage recommends for speed. Measured for both.
- Whether compression (zstd, level 1 by default) is worth its CPU on a
  one-core node.

**Disk:** every bucket has a maximum size, which becomes its Garage
quota, and the sum of a store's buckets has to fit its disk ceiling. Garage has quotas per bucket and none per store, so the sum is
the node's admission rule — refused with the numbers, as the resources
form refuses — and a full bucket answers its client with an S3 error
instead of filling a disk that other services share.

## Backups and restore

**Nightly, like a database's.** Garage's data directory is two things:
the metadata, a database, and the blocks, content-addressed files that
never change once written. Copying the metadata while it is written
risks a copy that does not open, so the backup asks for a snapshot first
(`CreateMetadataSnapshot`, node `self`) and copies the snapshot and the
blocks. A block is written before the metadata that names it, so blocks
copied after the snapshot hold every object the snapshot knows — as long
as nothing deletes one in between — and Garage waits ten minutes before
deleting a block nothing names (`BLOCK_GC_DELAY`, 600 s in
`src/block/manager.rs`). That is the window a copy has: a store whose
blocks take longer than that to copy can come back with an object whose
block is gone.

The copy carries the snapshot **in place of** the live `meta/db.sqlite`,
drops its `-wal` and `-shm`, and leaves out the snapshots directory, which
it would otherwise carry twice; the manifest says `Consistent`. A store
not running here gets a plain file copy, marked `CrashConsistent`,
because nothing asked Garage. Measured on the VM: the copied metadata
passes `PRAGMA integrity_check`, and a Garage started on the copy answers
the bucket, its object and its key.

**A restore of the node puts the volume back like any other**, and the
first convergence gives back, through `ImportKey`, any key the rows hold
and Garage does not.

**One store restores into a new one beside it**, as a database does, from
the Buckets tab — and **without its keys**, decided by Jorge on
2026-11-16: two stores never open with one credential, so a key that
leaked from the original does not open its copy too. What it does:

- The form finds the backup the way a database's restore does, through
  the same `find_copy`: the newest at or before the moment, here and at
  the schedule's destination. Both, because the first version looked at
  the destination only when nothing was here, and a backup taken before
  the schedule was set then beat last night's — for databases too. A
  destination that does not answer leaves the one here. A manifest entry
  now names the store's service, so a later store with the same name is
  not given this one's copy.
- `CreateStore` makes the copy with the original's memory, disk and
  allowlist, and a name and address of its own. The row carries
  `restored_from` (migration 0074).
- At its first deployment, before Garage starts, the volume is copied
  beside its directory and renamed into it, so a deployment killed half
  way leaves no metadata to be mistaken for a finished copy. A backup at
  the destination is fetched first, with `fetch_dir`, as for a database,
  and removed once the volume holds it; a volume already brought is not
  fetched again. The original's `peer_list` is left behind: it names the original's
  address, and the original is usually still there.
- Once Garage answers, every bucket it holds becomes a row with its
  quota, CORS origins and expiry read back from `GetBucketInfo`, and
  `restored_from` is cleared. None is public, because the public name is
  the original's. The convergence that follows deletes every key no row
  names, which is all of them.

Measured on the VM with `shop/files`: the copy came up on a new RPC
secret over the original's `node_key`, with both buckets, their rules,
and `uploads`' two objects. The original's key was answered "No such
key" by the copy and still listed the original. A read-only key made on
the copy read `hello.txt` and was refused a write, and was itself
unknown to the original. The public name stayed with the original, and
the copy's log shows no attempt to reach it. A moment before every
backup and a name already taken were each refused with a sentence, and
left nothing made.

And from the destination, the same day: the node's backups pointed at a
bucket of that copy (`s3://backups/node`, its endpoint the copy's own
port 3900), an object put in the original that no backup on the disk
held, and "Back up now". With two older backups of `shop/files` still on
the disk, the restore fetched the newest from the bucket, and the object
was in the copy, and what was fetched was gone from the disk once the
volume held it.

Every object up to then was smaller than 3 KB, which Garage keeps inside
its metadata, so no block had made the journey. A 5 MB object did,
through the bucket: the copy returned it with the same sha256, and a new
1 MB object written to the copy came back the same.

**What it costs**: a backup is the whole of what is stored. The Backup
tab already says the size of what it sends.

## Off until turned on

A node setting, **off by default**: with it off the node never
pulls Garage's image, the form for a store does not exist, and a store
row from a backup or another node is refused with a sentence. Turning it
on is a sentence that names the engine and its licence.

A node setting rather than a capability: capabilities are favours one
node grants another, and this is a decision about the machine. A store
that runs on another node needs the switch on **both**: here, because the
form lives here, and there, because that is where Garage runs. The owner
cannot read the other node's switch, so that node refuses the errand, and
the reason lands on the copy's row, which its report carries home.

## Runs on another node

Asked for by Jorge on 2026-11-17, against my claim that a service with a
volume cannot run elsewhere: a database is a service with a volume, and
it has "Runs on". A store is the same case with less in it.

**The node is chosen when the store is made, and kept for ever.** The
form offers the nodes that agreed to `store` for this one and report
`errand::STORES_SINCE` (0.38.0) or later; an older one would read the
errand as an unknown kind and refuse it, and the store would wait there.
The placement form refuses to move a store, and to make a second copy.

**The owner keeps the rows; the node running it keeps Garage.** Buckets,
keys, the name, the allowlist and the routes are written on the owner,
where the console that edits them is. A `Kind::Store` errand carries the
whole store each time — its secrets, every bucket, every key — and the
node running it makes its rows exactly that (`replace_contents`), matched
by bucket name and access key because ids are each node's own. A change to
buckets or keys is converged into the running Garage; a new image,
secret, version or ceiling is a deployment. What lands there is derived:
not editable there (`DERIVED`), evictable there.

**A key is made on the owner, in Garage's shape.** The secret is shown
once, on the page the request lands on, and the other node answers a
collection later. So the owner writes `GK` and 24 hex digits, and 64 hex
digits of secret, and the other node imports it (`ImportKey`, which
Garage keeps for a key coming back). It works when that node next
collects, not the moment the page shows it — the one thing that differs
from a store here.

**Deleting a bucket asks a report.** The owner cannot ask a Garage on
another machine whether a bucket is empty, so the node running it measures
every bucket on each report (`ReplicaState::buckets`, three seconds at
most) and the owner keeps the last answer (`bucket_usage`, migration
0075). Deletion is refused until that node has reported the bucket, and
while it reports anything in it. The node asks Garage again when the
errand arrives, and Garage refuses to delete a bucket holding an object,
so an upload that came after the report keeps the bucket there, named in
the errand's error, rather than losing it. The same report is what the
owner's pages show as each bucket's size.

**Every port of the copy has its own overlay port.** One overlay port per
copy reached its first named port, so a store elsewhere would have sent
its public-read name to its S3 port. A copy now binds one per container
port (`replica.overlay_ports`, migration 0075), reports them, and an edge
is given the one for its own name's port. The first keeps the copy's old
`overlay_port`, so an owner older than this still reaches it.

**Its backups are that node's**, as a database's are: the volume is a
directory there. Its restore card is not offered on the owner, and the
command refuses with the node's name.

## Refused, with a sentence

- A store on a node whose switch is off — on the owner at the form, and
  on the node running it on the copy's row.
- A second copy, and moving the one there is.
- A store on a node that has not agreed to `store`, or runs a release
  older than 0.38.0.
- A change to a store kept here for another node.
- Deleting a bucket of a store elsewhere before that node has reported
  it empty.
- A bucket name that is not one (with the rule), or one the store
  already has.
- A bucket whose name, `<bucket>.<domain>`, reaches no node — with the
  `*.<domain>` record that covers every bucket.
- A public bucket's own name typed as its second name.
- A request signed with signature version 2, at the edge, in S3's shape.
- A bucket whose maximum would take the store past its disk ceiling,
  with the numbers.
- **Deleting a bucket that holds objects.** Garage refuses it too
  (`DeleteBucket` answers 400), and emptying a large bucket from the node
  is a job, not a request. The page says how many objects it holds.

## Phases

1. **The engine on paper.** Written: `Kind::Garage`, migration 0072
   (`object_store`, `bucket`, `bucket_key`), the entities, `BucketName`,
   `CorsOrigin`, and `policies::garage` — the configuration it renders,
   with each claim above stated as a test. Nothing offered anywhere.
   `clippy` calls all of it dead until phase 2 calls it, so the two land
   together.
2. **A store on the VM.** The `is_managed()` questions split by name.
   Made from the form with scripting off, deployed with its
   configuration and secrets, routed over HTTPS by its name, answering
   `aws s3 ls` path-style. The ladder measured, and the switch.
3. **Buckets and keys.** Their pages, the convergence, a key shown once.
   A read-only key refused a write. Measured with aws-cli, boto3, the
   JavaScript SDK and rclone: a plain PUT, a GET with a range, a
   multipart upload of hundreds of MB through the edge, a listing with a
   delimiter, a batch delete, a copy, a presigned GET and PUT.
4. **CORS and expiry.** A browser uploading with a presigned URL.
5. **Public read.** Its name, its route, an object read without a
   signature, a listing refused.
6. **Backup and restore.**

**Where it stands (2026-11-16).** All six written; the gate passes.
Measured on the VM node with aws-cli through the edge: a store made from
the form with scripting off, a bucket, a read-write and a read-only key,
a PUT, a listing, a GET, the read-only key refused a write, a presigned
GET, an unsigned GET refused, the quota refusing a 2 MB object in a 1 MB
bucket with Garage's sentence, CORS and expiry as above, deletion refused
for a bucket holding an object, a revoked key stopping at once, public
read as above, `memory.high` at 224 MB under a 256 MB ceiling (11.5 MB in
use idle), the backup, and a restore into a copy, from the disk and from
a bucket ("Backups and restore"). **Not measured yet**: a real browser,
and anything with ACME on.

**The clients, measured the same day** (aws-cli 2, boto3 1.35.71,
`@aws-sdk/client-s3` 3.1170.0, rclone 1.68.2), each through the edge:
a PUT, a range GET returning exactly its bytes, a multipart upload (300
MB from aws-cli in 8 s, 50 MB from boto3, 40 MB from the JavaScript SDK,
30 MB from rclone) coming back byte for byte, a listing with a delimiter
answering its prefixes, a copy, a batch delete, a presigned GET and PUT.
Each one without path-style failed then, on 0.38.0, by asking DNS for
`<bucket>.<store>` — which is now each bucket's name. The node's own memory went from 27 to
30 MB while 300 MB went up and came back down; Garage's container
touched 226 MB, its `memory.high`, and was not killed.

Two clients needed a second setting on 0.38.0, both about presigned URLs.
The first is gone with the region `wabot`; the second is still on the page:

- **boto3 signs a presigned URL with SigV2** (`AWSAccessKeyId`,
  `Signature`, `Expires`) unless given `signature_version="s3v4"`.
  Garage reads only SigV4 and answers "does not support anonymous access
  yet" — 403, for a GET and a PUT alike.
- **The JavaScript SDK puts a CRC32 into a presigned PUT**
  (`x-amz-checksum-crc32` and `x-amz-sdk-checksum-algorithm`, signed),
  computed over the empty body it had when presigning. Every upload to
  that URL is then refused with `InvalidDigest`.
  `requestChecksumCalculation: "WHEN_REQUIRED"` leaves it out.

What a browser would see, with `curl` sending its `Origin`: the
preflight for a presigned PUT answered for a listed origin, and the PUT
and one part of a multipart upload each answered with `etag` and
`access-control-expose-headers: ETag`, which is what completing the
upload in a browser needs.

Every sentence a phase adds has its Spanish in that phase. "Garage" is a
product name and "bucket" is the word S3 users use in both languages;
neither is translated.

**Each bucket at its own name (2026-11-17).** Measured on the VM with
nothing but the endpoint and `region = wabot`: aws-cli (path), boto3
(path: a PUT, a GET, a 20 MB multipart, a listing, a presigned GET and
PUT), `@aws-sdk/client-s3` 3.1170.0 (`media.files.…`: a PUT, a GET, a
listing, a presigned PUT and GET), rclone both ways. boto3 told
`us-east-1` signed again for `wabot`; its presigned URL there is SigV2
and was refused with Amazon's sentence. The JavaScript SDK without
`requestChecksumCalculation` still fails a presigned PUT, as the page
says. A bucket whose name did not resolve was refused with the record;
a restored copy named the two buckets whose names pointed at it.

**A key made while Garage starts is no longer deleted.** Found on the
same walk: the deployment's pass read the rows, waited half a minute for
Garage, and deleted a key made meanwhile — and Garage keeps a deleted
key's id for ever, so giving it back failed with 409 at every pass after.
`garage::converge` reads the rows once Garage answers, one pass at a
time.

**A key Garage deleted no longer stops the store.** Such a row — a
backup taken before a revoke brings one back — stopped every pass at that
key: no key after it and no bucket's permissions were applied, a new key
was rolled back, and the reason was Garage's 409 without the key's name.
Now the pass applies everything else and the copy's row says "Garage has
deleted the key “…” of … and never takes a deleted key back, so it opens
nothing: revoke it and make another"; revoking it runs a pass that clears
the sentence. Measured on the VM: the key deleted in Garage alone, a
rules change taken with no error, a good key's permissions put back by
the same pass, a new key made and opening its bucket, and the sentence
gone after the revoke.

**"Runs on" (2026-11-17).** Written and covered by the gate — the errand
on both sides, a key made in Garage's shape, deletion by report, the
refusals, per-port overlay ports. **Not run between two machines yet**.
The two VMs can join each other since 2026-11-20 (`docs/network.md`, "A
self-signed authority"), so it no longer waits for node-0 and node-l1.

## Later

- More than one copy. Garage replicates between its own nodes, and the
  overlay is a network it could use; that is a design of its own.
- Changing a store's domain: every bucket's name, route and
  certificate hang from it.

## Not decided yet

Nothing that is Jorge's. What is open is measured, and "Sizes" lists it.
