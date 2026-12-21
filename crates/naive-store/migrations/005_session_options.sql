-- A JSON object with the backend options chosen for this session.
ALTER TABLE sessions ADD COLUMN options TEXT NOT NULL DEFAULT '{}';
PRAGMA user_version = 5;
