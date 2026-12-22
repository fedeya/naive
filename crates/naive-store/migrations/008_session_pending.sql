-- Whether the session still waits for its directory. Until then, the directory
-- column has the project, where the agent must not start.
ALTER TABLE sessions ADD COLUMN pending INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version = 8;
