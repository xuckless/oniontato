-- Conversations, delivery and files. Kinds and protections are the protocol's numbers.

CREATE TABLE conversations (
    id                  BLOB PRIMARY KEY,
    org_id              BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    kind                INTEGER NOT NULL,
    protection          INTEGER NOT NULL,
    name                TEXT NOT NULL,
    topic               TEXT NOT NULL,
    private             INTEGER NOT NULL,
    announcement        INTEGER NOT NULL,
    disappear_after_ms  INTEGER NOT NULL DEFAULT 0,
    epoch               INTEGER NOT NULL DEFAULT 0,
    last_commit         BLOB,                    -- SHA-256 of the device and commit that made this epoch
    last_seq            INTEGER NOT NULL DEFAULT 0,
    created_at          INTEGER NOT NULL,
    created_by          BLOB,                    -- NULL: the server
    direct_key          BLOB UNIQUE              -- direct only: both user ids, the lower first
);
CREATE INDEX conversations_by_org ON conversations (org_id);

CREATE TABLE conversation_members (
    conversation_id BLOB NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    user_id         BLOB NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    PRIMARY KEY (conversation_id, user_id)
);
CREATE INDEX conversation_members_by_user ON conversation_members (user_id);

-- Events a device has not acknowledged. AUTOINCREMENT: an id is never used twice.
CREATE TABLE mailbox (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id  BLOB NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    event      BLOB NOT NULL                     -- an encoded Event without its id
);
CREATE INDEX mailbox_by_device ON mailbox (device_id, id);

-- What a device already sent, so that sending again changes nothing.
CREATE TABLE sent (
    device_id  BLOB NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    client_id  BLOB NOT NULL,
    seq        INTEGER NOT NULL,
    sent_at    INTEGER NOT NULL,
    PRIMARY KEY (device_id, client_id)
);

-- Server-readable conversations only.
CREATE TABLE history (
    conversation_id BLOB NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    seq             INTEGER NOT NULL,
    sent_at         INTEGER NOT NULL,
    sender_user_id  BLOB NOT NULL,
    sender_device_id BLOB NOT NULL,
    content         BLOB NOT NULL,
    text            TEXT NOT NULL,               -- lowercase, for search
    PRIMARY KEY (conversation_id, seq)
);

CREATE TABLE files (
    id              BLOB PRIMARY KEY,
    org_id          BLOB NOT NULL REFERENCES orgs (id) ON DELETE CASCADE,
    conversation_id BLOB NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    user_id         BLOB NOT NULL,
    size            INTEGER NOT NULL,            -- reserved: counts against storage from the start
    chunks          INTEGER NOT NULL,
    ready           INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    expires_at      INTEGER NOT NULL
);
CREATE INDEX files_by_org ON files (org_id, created_at);

CREATE TABLE file_chunks (
    file_id BLOB NOT NULL REFERENCES files (id) ON DELETE CASCADE,
    idx     INTEGER NOT NULL,
    size    INTEGER NOT NULL,
    PRIMARY KEY (file_id, idx)
);

-- Bytes moved by a member in one day; `kind` is the setting that limits it.
CREATE TABLE file_usage (
    user_id BLOB NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    day     INTEGER NOT NULL,
    kind    TEXT NOT NULL,
    bytes   INTEGER NOT NULL,
    PRIMARY KEY (user_id, day, kind)
);
