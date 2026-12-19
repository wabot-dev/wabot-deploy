-- Agents over the Model Context Protocol (`docs/mcp.md`): what a project
-- lets one hold, the programs that asked to connect, the connections a
-- person agreed to, and what each was granted and until when.

-- The most any agent can ever hold on a project: 'nobody', 'queries' or
-- 'control'. Born closed, and every project that exists is closed too:
-- "agents may come here" is something a person writes down.
ALTER TABLE project ADD COLUMN "agents" TEXT NOT NULL DEFAULT 'nobody';

-- A program that asked to connect: registered here, or named by the URL
-- of a document it publishes, kept until that copy goes stale. Its name
-- is its own word. `fresh_until` is in seconds, as the authorization
-- server counts; the other two are milliseconds, as everything else here.
CREATE TABLE agent_client (
    client_id     TEXT PRIMARY KEY,
    kind          TEXT    NOT NULL,
    name          TEXT,
    uri           TEXT,
    logo_uri      TEXT,
    redirect_uris TEXT    NOT NULL,
    fresh_until   INTEGER,
    created_at    INTEGER NOT NULL,
    used_at       INTEGER
);

-- A request to connect while the person decides, and then its code until
-- the client redeems it. `binding` is the browser that started it, hashed.
-- `expires_at` is in seconds.
CREATE TABLE agent_authorization (
    id             TEXT PRIMARY KEY,
    status         TEXT    NOT NULL,
    client_id      TEXT    NOT NULL,
    redirect_uri   TEXT    NOT NULL,
    state          TEXT,
    code_challenge TEXT    NOT NULL,
    issuer         TEXT    NOT NULL,
    resource       TEXT    NOT NULL,
    scope          TEXT    NOT NULL DEFAULT '',
    binding        TEXT,
    subject        TEXT,
    code_hash      TEXT UNIQUE,
    expires_at     INTEGER NOT NULL,
    family         TEXT
);

CREATE INDEX agent_authorization_expires ON agent_authorization (expires_at);

-- An agent a person connected: one client, for one account, at one of
-- the node's names. It says who is calling and nothing about what they
-- may do. `client_name` is what the client called itself that day, kept
-- so the list still names it after the client's row is gone.
CREATE TABLE agent_connection (
    id           TEXT PRIMARY KEY,
    account_id   TEXT    NOT NULL REFERENCES account (id) ON DELETE CASCADE,
    client_id    TEXT    NOT NULL,
    client_name  TEXT    NOT NULL,
    issuer       TEXT    NOT NULL,
    resource     TEXT    NOT NULL,
    scope        TEXT    NOT NULL DEFAULT '',
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL,
    last_address TEXT,
    revoked_at   INTEGER
);

CREATE INDEX agent_connection_account ON agent_connection (account_id);

-- A token is a hash that points at its connection. A refresh token that
-- was exchanged stays for a week, not live, because presenting it again
-- is how a stolen one is noticed. `expires_at` is in seconds, on an
-- access token.
CREATE TABLE agent_token (
    hash          TEXT PRIMARY KEY,
    connection_id TEXT    NOT NULL REFERENCES agent_connection (id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL,
    live          INTEGER NOT NULL DEFAULT 1,
    created_at    INTEGER NOT NULL,
    expires_at    INTEGER
);

CREATE INDEX agent_token_connection ON agent_token (connection_id);

-- What an agent asked for on a project, and what a person gave it. While
-- pending, `expires_at` is when the request lapses; once approved, when
-- the grant ends. `code` is shown in the chat and on the approval page: a
-- request that did not come from the chat in front of the person has one
-- they have never seen.
CREATE TABLE agent_grant (
    id            TEXT PRIMARY KEY,
    connection_id TEXT    NOT NULL REFERENCES agent_connection (id) ON DELETE CASCADE,
    project_id    TEXT    NOT NULL REFERENCES project (id) ON DELETE CASCADE,
    asked         TEXT    NOT NULL,
    level         TEXT,
    reason        TEXT    NOT NULL DEFAULT '',
    code          TEXT    NOT NULL,
    status        TEXT    NOT NULL,
    created_at    INTEGER NOT NULL,
    answered_at   INTEGER,
    expires_at    INTEGER NOT NULL
);

CREATE INDEX agent_grant_connection ON agent_grant (connection_id);
CREATE INDEX agent_grant_project ON agent_grant (project_id);
