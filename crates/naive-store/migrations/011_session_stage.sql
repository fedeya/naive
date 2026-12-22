-- Where a session is in the user's workflow.
ALTER TABLE sessions ADD COLUMN stage TEXT;
-- A deleted session leaves an empty row. Other clients learn about it from
-- there, and its ID never names another session.
ALTER TABLE sessions ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version = 11;
