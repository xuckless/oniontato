-- Ids are 16 random bytes; a device's id is the 32 byte hash of its public key. Times are Unix milliseconds. Roles and
-- platforms are the protocol's numbers.

CREATE TABLE meta (key TEXT PRIMARY KEY, value BLOB NOT NULL);

CREATE TABLE orgs (
    id          BLOB PRIMARY KEY,
    slug        TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    icon        BLOB,
    icon_id     TEXT NOT NULL DEFAULT '',    -- org.icon; changes with the picture
    banner      BLOB,
    banner_id   TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL
);

-- The org's own roles. Their columns are named apart from the users' ones, which they are joined to.
CREATE TABLE roles (
    role_id BLOB PRIMARY KEY,
    org     BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    title   TEXT NOT NULL,
    base    INTEGER NOT NULL,
    grants  TEXT NOT NULL,                   -- "who may" settings, separated by commas
    UNIQUE (org, title)
);

CREATE TABLE users (
    id             BLOB PRIMARY KEY,
    org_id         BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    username       TEXT NOT NULL,            -- lowercase, permanent, never reused
    display_name   TEXT NOT NULL,
    account_key    BLOB NOT NULL,
    role           INTEGER NOT NULL,
    custom_role    BLOB REFERENCES roles (role_id) ON DELETE SET NULL,
    leaves_at      INTEGER,                  -- guests: when their time is over
    joined_at      INTEGER NOT NULL,
    last_seen_at   INTEGER NOT NULL DEFAULT 0,
    avatar         BLOB,
    avatar_version INTEGER NOT NULL DEFAULT 0,
    suspended      INTEGER NOT NULL DEFAULT 0,
    removed_at     INTEGER,                  -- kicked or banned: the row stays, the name stays taken
    UNIQUE (org_id, username)
);

CREATE TABLE bans (
    org_id      BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    account_key BLOB NOT NULL,
    reason      TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (org_id, account_key)
);

CREATE TABLE devices (
    id           BLOB PRIMARY KEY,
    user_id      BLOB NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    org_id       BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    key          BLOB NOT NULL,
    cert         BLOB NOT NULL,
    name         TEXT NOT NULL,
    platform     INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    revoked_at   INTEGER,
    recovered_at INTEGER                    -- added by a recovery kit, at this time
);
CREATE INDEX devices_by_user ON devices (user_id);

-- Who waits for an admin: newcomers (user_id is NULL), and new devices of members.
CREATE TABLE approvals (
    id           BLOB PRIMARY KEY,
    org_id       BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    user_id      BLOB REFERENCES users (id) ON DELETE CASCADE,
    username     TEXT NOT NULL,
    display_name TEXT NOT NULL,
    account_key  BLOB NOT NULL,
    device_id    BLOB NOT NULL UNIQUE,
    device_key   BLOB NOT NULL,
    cert         BLOB NOT NULL,
    device_name  TEXT NOT NULL,
    platform     INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    recovery     INTEGER                    -- came with a recovery kit; 1: the other devices go once it is in
);
CREATE INDEX approvals_by_org ON approvals (org_id, created_at);

CREATE TABLE sessions (
    token_hash   BLOB PRIMARY KEY,           -- SHA-256 of the token
    device_id    BLOB NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    last_used_at INTEGER NOT NULL
);
CREATE INDEX sessions_by_device ON sessions (device_id);

CREATE TABLE invites (
    id         BLOB PRIMARY KEY,
    org_id     BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    code_hash  BLOB NOT NULL UNIQUE,         -- SHA-256 of the code
    created_by BLOB REFERENCES users (id),   -- NULL: the server owner, from the dashboard
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    uses_left  INTEGER NOT NULL,
    role       INTEGER NOT NULL,
    revoked_at INTEGER
);
CREATE INDEX invites_by_org ON invites (org_id);

CREATE TABLE policy_values (
    org_id BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    key    TEXT NOT NULL,
    value  TEXT NOT NULL,                    -- JSON
    PRIMARY KEY (org_id, key)
);

CREATE TABLE key_packages (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id  BLOB NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    data       BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    -- Claimed for the commit that ends this epoch of this conversation. Everyone who makes that commit gets the same
    -- package, since only one of them wins.
    claimed_conversation BLOB,
    claimed_epoch INTEGER
);
CREATE INDEX key_packages_by_claim ON key_packages (claimed_conversation);
CREATE INDEX key_packages_by_device ON key_packages (device_id);

CREATE TABLE audit_log (
    id     INTEGER PRIMARY KEY AUTOINCREMENT,
    org_id BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    at     INTEGER NOT NULL,
    who    TEXT NOT NULL,
    what   TEXT NOT NULL
);
CREATE INDEX audit_by_org ON audit_log (org_id, id);

CREATE TABLE access_log (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    org_id    BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    at        INTEGER NOT NULL,
    address   TEXT NOT NULL,
    device_id BLOB NOT NULL
);
CREATE INDEX access_by_org ON access_log (org_id, at);
