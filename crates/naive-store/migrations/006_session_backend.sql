-- The backend chosen for a session that has no conversation yet.
ALTER TABLE sessions ADD COLUMN backend TEXT;
PRAGMA user_version = 6;
