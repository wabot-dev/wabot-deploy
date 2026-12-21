-- An agent may be granted something on the node itself, and not only on a
-- project (`docs/mcp.md`, "The node is a scope too"): what its
-- administrator does to the machine, the network and the organisations.
--
-- A grant with no project is one on the console it was asked at. So
-- `project_id` stops being required, and SQLite cannot drop a NOT NULL:
-- the table is rebuilt. It is one migration old.

ALTER TABLE agent_grant RENAME TO agent_grant_old;

CREATE TABLE agent_grant (
    id            TEXT PRIMARY KEY,
    connection_id TEXT    NOT NULL REFERENCES agent_connection (id) ON DELETE CASCADE,
    -- NULL is the node itself.
    project_id    TEXT    REFERENCES project (id) ON DELETE CASCADE,
    asked         TEXT    NOT NULL,
    level         TEXT,
    reason        TEXT    NOT NULL DEFAULT '',
    code          TEXT    NOT NULL,
    status        TEXT    NOT NULL,
    created_at    INTEGER NOT NULL,
    answered_at   INTEGER,
    expires_at    INTEGER NOT NULL
);

INSERT INTO agent_grant
    ("id", "connection_id", "project_id", "asked", "level", "reason", "code", "status",
     "created_at", "answered_at", "expires_at")
SELECT "id", "connection_id", "project_id", "asked", "level", "reason", "code", "status",
       "created_at", "answered_at", "expires_at"
FROM agent_grant_old;

DROP TABLE agent_grant_old;

CREATE INDEX agent_grant_connection ON agent_grant (connection_id);
CREATE INDEX agent_grant_project ON agent_grant (project_id);
