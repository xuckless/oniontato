-- Who was taken out of which conversation, or left it, so that an app that was away still learns it: the event that
-- says so is not kept for ever, and a conversation merely not listed is never taken for one the member left.
CREATE TABLE removals (
    conversation_id BLOB NOT NULL,               -- no foreign key: the conversation may be gone
    user_id         BLOB NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    at              INTEGER NOT NULL,
    PRIMARY KEY (conversation_id, user_id)
);
CREATE INDEX removals_by_user ON removals (user_id);
