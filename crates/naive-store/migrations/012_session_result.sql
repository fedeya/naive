ALTER TABLE sessions ADD COLUMN last_result TEXT;
ALTER TABLE sessions ADD COLUMN completed_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sessions ADD COLUMN read_at INTEGER NOT NULL DEFAULT 0;
-- Size of the suffix containing the saved anchor. NULL means full history.
ALTER TABLE sessions ADD COLUMN anchor_window INTEGER;
PRAGMA user_version = 12;
