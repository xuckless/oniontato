-- Devices added by a recovery kit, and requests for approval made with one.
ALTER TABLE devices ADD COLUMN recovered_at INTEGER;    -- added by a recovery kit, at this time
ALTER TABLE approvals ADD COLUMN recovery INTEGER;      -- came with a recovery kit; 1: the other devices go once it is in
