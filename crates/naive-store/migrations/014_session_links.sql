-- Plugins choose the link keys and the meaning of their states.
ALTER TABLE sessions ADD COLUMN links TEXT NOT NULL DEFAULT '{}';
PRAGMA user_version = 14;
