-- Older sessions have no recorded time. The sidebar breaks ties by creation order.
ALTER TABLE sessions ADD COLUMN updated_at INTEGER NOT NULL DEFAULT 0;
PRAGMA user_version = 9;
