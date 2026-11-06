//! The schema, applied by `anole.db.migrate` at startup. Append new
//! migrations; never edit one that shipped. Times are Unix milliseconds.
const anole = @import("anole");

pub const all = [_]anole.db.Migration{
    .{ .version = 1, .name = "accounts_devices", .sql = 
    \\CREATE TABLE users (
    \\    id BLOB PRIMARY KEY CHECK (length(id) = 16),
    \\    username TEXT NOT NULL UNIQUE CHECK (username = lower(username)),
    \\    account_key BLOB NOT NULL UNIQUE CHECK (length(account_key) = 32),
    \\    display_name TEXT NOT NULL,
    \\    avatar BLOB,
    \\    avatar_mime TEXT,
    \\    is_admin INTEGER NOT NULL DEFAULT 0,
    \\    created_at INTEGER NOT NULL,
    \\    updated_at INTEGER NOT NULL
    \\) STRICT;
    \\
    \\CREATE TABLE devices (
    \\    device_id BLOB PRIMARY KEY CHECK (length(device_id) = 32),
    \\    user_id BLOB NOT NULL REFERENCES users (id),
    \\    cert BLOB NOT NULL CHECK (length(cert) = 64),
    \\    name TEXT NOT NULL,
    \\    platform INTEGER NOT NULL,
    \\    created_at INTEGER NOT NULL,
    \\    last_seen_at INTEGER NOT NULL,
    \\    revoked_at INTEGER
    \\) STRICT;
    \\CREATE INDEX devices_user ON devices (user_id);
    \\
    \\CREATE TABLE invites (
    \\    id BLOB PRIMARY KEY CHECK (length(id) = 16),
    \\    code_hash BLOB NOT NULL UNIQUE CHECK (length(code_hash) = 32),
    \\    created_by BLOB REFERENCES users (id), -- NULL: the bootstrap invite
    \\    created_at INTEGER NOT NULL,
    \\    expires_at INTEGER NOT NULL,
    \\    used_by BLOB REFERENCES users (id),
    \\    used_at INTEGER,
    \\    revoked_at INTEGER
    \\) STRICT;
    \\CREATE INDEX invites_creator ON invites (created_by);
    \\
    \\CREATE TABLE sessions (
    \\    token_hash BLOB PRIMARY KEY CHECK (length(token_hash) = 32),
    \\    device_id BLOB NOT NULL REFERENCES devices (device_id) ON DELETE CASCADE,
    \\    expires_at INTEGER NOT NULL
    \\) STRICT;
    \\CREATE INDEX sessions_device ON sessions (device_id);
    \\
    \\CREATE TABLE key_packages (
    \\    id INTEGER PRIMARY KEY,
    \\    device_id BLOB NOT NULL REFERENCES devices (device_id) ON DELETE CASCADE,
    \\    data BLOB NOT NULL,
    \\    created_at INTEGER NOT NULL,
    \\    claimed_at INTEGER
    \\) STRICT;
    \\CREATE INDEX key_packages_device ON key_packages (device_id, claimed_at);
    },
};
