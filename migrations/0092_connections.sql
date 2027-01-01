-- A managed database has users beside its administrator, each with less
-- than the administrator may do, and a service holds a connection to a
-- database or to a bucket of its own project (`docs/connections.md`).
--
-- A connection is a reference and never a value: what a variable is set
-- to is worked out when the service is deployed, so a name or a
-- certificate that changed is the one the next deployment carries.

CREATE TABLE database_user (
    id         TEXT PRIMARY KEY,
    service_id TEXT    NOT NULL REFERENCES service (id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    password   TEXT    NOT NULL,
    access     TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (service_id, name)
);

CREATE TABLE service_connection (
    id               TEXT PRIMARY KEY,
    service_id       TEXT    NOT NULL REFERENCES service (id) ON DELETE CASCADE,
    -- The database or the store.
    target_id        TEXT    NOT NULL REFERENCES service (id) ON DELETE CASCADE,
    bucket_id        TEXT    REFERENCES bucket (id) ON DELETE CASCADE,
    -- The credential made for it, which goes when it does.
    database_user_id TEXT    REFERENCES database_user (id) ON DELETE CASCADE,
    bucket_key_id    TEXT    REFERENCES bucket_key (id) ON DELETE CASCADE,
    -- `[["DATABASE_URL", "url"], …]`
    variables        TEXT    NOT NULL DEFAULT '[]',
    created_at       INTEGER NOT NULL
);

CREATE INDEX service_connection_service ON service_connection (service_id);
CREATE INDEX service_connection_target ON service_connection (target_id);
