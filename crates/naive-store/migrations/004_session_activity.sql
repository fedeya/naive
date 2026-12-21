-- Other clients reload a provider-owned transcript when this counter changes.
ALTER TABLE sessions ADD COLUMN activity INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version = 4;
