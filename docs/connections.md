# Connections

A service that holds a database or a bucket of its own project, by a
credential made for it alone and a reference in place of a value.

Asked for by Jorge on 2026-12-31, after agents were given a way to have
the node make a secret nobody had (`docs/mcp.md`, "A value the node
makes"). What was left: a service reached a managed database by a string
a person copied out of the console into a variable — so an agent could
not give a service a database at all without being shown the password,
and the password was the administrator's.

His three answers the same day, to what the first proposal left open:

- **Connecting asks its person first**, when an agent does it.
- **The node may make a new key** to a bucket for the service. Until
  then a key was made by a person in the console and nowhere else
  (`docs/mcp.md`, "What stays in the console"); a key made for a
  connection is the one exception, and the agent is never shown it.
- **A database is to have connections that are not its
  administrator's**, with less than it may do.

## A reference, never a value

A connection names what it is to and which of its facts each variable
takes:

```
api  →  orders          DATABASE_URL = url      PGPASSWORD = password
api  →  files/uploads   S3_ENDPOINT = endpoint  S3_SECRET = secret-key
```

Nothing of it is a string. The node works the values out **when it
deploys the service**, from the rows as they are then
(`infra::deploy::connections`), in the one place a service's environment
is put together (`Deployer::environment_of`): its shared groups, then
its connections over them, then what is set on the service itself, which
has always been the last word.

That is the reason it is not a copy. A connection string is made of
things that move: the database's name, the node's domain, who signs its
certificate — a public authority signs only the qualified name, and the
node's own is named in the string as `sslrootcert`. A string written
into a variable the day of the connection is wrong the day any of those
changes, and what the service says then is a TLS error about something
nobody touched. The next deployment of a connected service carries what
is true now.

| What it is to | A variable may take |
|---|---|
| a database | `url`, `url-read` (the read-only copies), `host`, `port`, `user`, `password`, `database` |
| a bucket | `endpoint`, `region`, `bucket`, `access-key`, `secret-key` |

- **Same project only.** The thing is looked up in the service's own
  project by its slug, so a name from another project is not found
  rather than refused.
- **A name the service sets itself wins**, and is refused when the
  connection is made rather than silently outranking it. A name two
  connections would set is refused too.
- **A database is reached by its qualified name when it has one**,
  because that is on its certificate whoever signed it, and by
  `<database>.<project>` on a node with no domain. `verify-full`
  always, as on the console's page: the string is built by the one
  function both use (`Database::url_as`).
- **A bucket's endpoint is the store's own name on the project's
  network**, `http://<store>.<project>:3900`. A service of the project
  reaches it there with no list of who may connect standing before it,
  where the store's public name goes through the edge and its list.
- **A connection to something that is gone sets nothing.** An unset
  variable is said by the service at once; a wrong one is said by
  whatever it reached.

## A credential of its own

Connecting makes one, and it is the connection's: it goes when the
connection does, and so the moment a service is disconnected what it is
still running stops reaching the thing.

**A bucket: a key**, named `svc-<service>`, to that one bucket, reading
or reading and writing. It is a key like any other on the bucket's page,
where a person can see it is there and revoke it.

**A database: a user**, named `svc_<service>`, with one of three things:

| Access | It may |
|---|---|
| `read` | read every table, and change nothing |
| `write` | read and write rows, and make or alter no table |
| `all` | everything inside the database, its tables included — what a service that runs its own migrations needs — and nothing of the server: no user, no other database, no file |

A person makes users too, on the database's page, for whatever is not a
service of the project: a report, somebody's client. Those are named by
them and stay until they are deleted.

### How PostgreSQL holds them

Two roles PostgreSQL already has, since 14: `pg_read_all_data` and
`pg_write_all_data`. They read and write every table **whoever made
it**, so a table the administrator creates tomorrow is readable by a
user made today, with no grant to remember — which is what grants table
by table always forget. `all` adds `CREATE` on the database and on
`public`.

- **Every user the node made is a member of `wabot_users`**, a role
  that logs in nowhere. That is how the node tells its own from one
  somebody made by hand: it drops a member no row names, and never looks
  at anything else in the server.
- **A user left with less hands its tables to the administrator.**
  Whoever owns a table writes it whatever else they hold, so a user made
  with `all` and brought down to `read` went on writing the tables it
  had created. Seen on a PostgreSQL 17, and the statements `REASSIGN
  OWNED` for every user that is not `all`.
- **A user that goes is dropped after what it owned is handed over**,
  and what it had open is ended.
- **Asking again for a connection a service has keeps its user**, with
  what it may now do. Dropping it and making it again would hand the
  tables it made to the administrator, and a service with `all` could
  then not alter its own.
- A name is `[a-z0-9_]` and a password alphanumeric, so nothing in a
  statement is text it has to escape (`database_user::name_from`).

### Written into the running server

A database's users are on its instruction (`errand::Database::users`),
whole, for the node holding the primary, and they **start no
container**: restarting a database to let one more reader in would cut
every other. The node holding the primary makes the server agree with
them (`infra::deploy::users`), with the engine's own `psql` in a
container of the engine's own image, as it asks about replication:

- after every deployment of the primary, whether it started the copy or
  left it running, for as long as a server that is starting takes to
  answer;
- and at once when a user is made, changed or deleted, so that a user
  works the moment it is said to exist, as a bucket's key does. A
  primary on another node is told and makes it when it hears; a database
  that is not running makes it when it starts. The answer says which.

`None` on an instruction is nothing said about users — a node holding
only a standby, an owner older than this — and nothing is touched. An
empty list takes every one away.

`errand::USERS_SINCE` is 0.53.0: a node older than it holds a primary
nobody but its administrator can log in to, so a user is refused for a
database whose primary is there. **It has to be the version this ships
in.**

### Only PostgreSQL so far

- **MySQL**: only `root` at the server's own socket may create a user,
  and the node has no way yet to run a command inside a container that
  is running. Either it learns to (containerd's `Exec`), or a user costs
  a restart with an init file.
- **Valkey**: its users are a file the server reads when it starts, and
  the node's own user there may not reload it. The first user would cost
  a restart; the ones after need not.

Until then a connection to either is refused with a sentence saying so,
after its person was asked: the administrator's string is still read by
a person in the console.

## Taking one away, and what cannot be deleted

- **Disconnecting deletes the credential at once**, and the variables
  are unset at the service's next deployment.
- **Deleting a service takes its connections' credentials with it.**
- **A database or a store that services are connected to is not
  deleted** until they are disconnected, as a shared group a service
  takes is not: each would go on running with variables that lead
  nowhere.
- **A user a service connects as is not deleted from the database's
  page**: it goes with the connection.

## For an agent

`connect_service` and `disconnect_service` (`docs/mcp.md`), with control
on the project. Both ask first. The question says which service is given
what, what it may do there and which variables it sets; the answer names
the user or the key and whether the database has it yet. No value is in
either, in `describe_service` — which lists each connection, as whom,
and the variables with the fact each takes — or in Activity.

**What the agent has done is put a credential where it can be read.**
Whoever decides what a service runs can make it print its environment
(`docs/mcp.md`, "With control, secrecy cannot be promised"), and until
this a database's password was something no agent could reach at all.
That is what its person is asked about, and the reason the user holds
only what was asked for.

## In the console

The same commands, behind forms: nothing here is something only an
agent can do, or only a person.

- **A service's Environment tab lists its connections** above its
  shared groups: what each is to, as whom and with what access, and the
  variables with the fact each takes. *Connect* is a page of its own —
  what to, what it may do, the variables as `KEY=field` lines — and
  *Disconnect* asks first, saying the credential goes at once.
- **A PostgreSQL database's page has a Users card**: each user, what it
  may do, the service it was made for, and its connection string behind
  the same fold the administrator's is. *Create user* makes one by a
  name a person chooses. A user a service connects as has no button
  there: it goes with the connection, where the page says what stops.
- A database shows its users only where they are made: not on a node
  holding it for another, and not for MySQL or Valkey.

Each user is a block and not a table row. A connection string in a
table cell made the table as wide as the string and the card with it,
which is how it was first drawn and what a look at it in a browser
showed.

## Where it stands

2026-12-31. Built, in the working tree, in no release. Migration
`0092_connections`. `errand::USERS_SINCE` says 0.53.0 for the version it
is expected to ship in.

**Walked on the VM** (`wabot-dev`, PostgreSQL 17.12, Garage), with
`scripts/vm_agents.py` as the agent and `vm_console` as the person:

- **The statements, against the server**, before anything was built on
  them: a `read` user read and could not write or make a table; `write`
  wrote rows and made none; `all` made a table the other two then read
  and wrote; none could make a role, a database, read a file, or drop or
  alter the administrator's table. A user taken off the list was dropped
  and could not log in, and its table was the administrator's. Run
  twice, they changed nothing. **And a user brought down from `all` to
  `read` went on writing the table it had made**, which is what
  `REASSIGN OWNED` for a lesser user fixes; seen again after, refused.
- **A service connected to a database by an agent**: asked first; then
  `svc_whoami` in the server with the two roles it should hold, seven
  variables in the service's container with no value in the answer, and
  the URL it held reaching the database over TLS with `verify-full`,
  reading and writing and refused a table. The read pool's URL answered.
  A wrong password and a connection without TLS were refused.
- **Access raised to `all` and lowered to `read` in place**: the same
  user, the database never restarted (one pid throughout), and each
  change true in the server by the time the answer came.
- **The role dropped by hand, then the database deployed**: the role was
  back once the server answered.
- **Disconnected**: the role gone at once, the variables out of the
  container after its deployment.
- **The same from the console**: a user made by a person, a bad name
  refused, a service connected from the form, the user shown as that
  service's with no button, a connected database refused deletion,
  disconnected, the person's user deleted.
- **A bucket**: the store mints the key when the connection is made; the
  service's own `/etc/hosts` names `files.pushes`; with the variables
  from its container and from its own network, a `PUT`, a `GET` and a
  `DELETE` signed with the key succeeded, and a wrong secret and no key
  were answered 403 — on a store closed to everybody. The key was on the
  bucket's page as `svc-whoami`, and gone from it after the
  disconnection.

**Not run:**

- A database whose primary is on another node: the user travels on the
  instruction and that node writes it, and the second VM was stopped.
- A request with a bucket's key *after* the disconnection. The key was
  off the bucket's page and its row gone, by the command the page's
  Revoke runs.
- A service that keeps a pool of connections open across a change of
  access, and one dropped mid-transaction.
- PostgreSQL 15, 16 and 18. The two roles this leans on are in all of
  them; only 17 was asked.
- A service whose copy runs on another node than the database's.
- The pages in a browser at a desktop's width, in Safari or Firefox:
  they were looked at in Chrome at a phone's width.

**Open:**

- MySQL and Valkey have no users yet (above).
- Nothing rotates a user's password. Disconnecting and connecting again
  makes a new user with a new one, and hands over what the old one made.
- A user's connection string is on the database's page for whoever may
  deploy, as the administrator's is.
- Only a deployment, or a change to the users, writes them into the
  server. One removed by hand inside the database stays gone until then.
- A shared group cannot hold a connection: two services that want the
  same database each hold their own, with their own user.
- An organisation's quota counts nothing for a user or a key.

## In the code

| | |
|---|---|
| `migrations/0092_connections.sql` | `database_user`, `service_connection` |
| `domain::entities::database_user` | `Access`, the names |
| `domain::entities::connection` | `Field`, what a variable may take |
| `domain::policies::postgres::users_script` | the statements |
| `infra::deploy::users` | written into the running primary |
| `infra::deploy::connections` | the values, at deployment |
| `features::databases::create_database_user_command`, `delete_…` | a user |
| `features::services::connect_service_command`, `disconnect_…` | a connection |
| `features::agents::agent_connect_service`, `agent_disconnect_service` | the tools |
