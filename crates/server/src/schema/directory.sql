-- Who is posted in the public directory, besides what the other tables already say.
ALTER TABLE users ADD COLUMN kit_directory INTEGER NOT NULL DEFAULT 0;   -- a recovery kit of theirs holds a key
-- The key of the org's links without an invite changes with this.
ALTER TABLE orgs ADD COLUMN link_generation INTEGER NOT NULL DEFAULT 0;

CREATE TRIGGER link_after_sign_out AFTER UPDATE OF revoked_at ON devices
WHEN old.revoked_at IS NULL AND new.revoked_at IS NOT NULL
BEGIN
    UPDATE orgs SET link_generation = link_generation + 1 WHERE id = new.org_id;
END;

CREATE TRIGGER link_after_moderation AFTER UPDATE OF suspended, removed_at ON users
WHEN new.suspended > old.suspended OR (old.removed_at IS NULL AND new.removed_at IS NOT NULL)
BEGIN
    UPDATE orgs SET link_generation = link_generation + 1 WHERE id = new.org_id;
END;
