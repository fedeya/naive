-- Without an ID, a nonzero item ordinal refers to the old message-only list.
ALTER TABLE sessions ADD COLUMN anchor_item_id TEXT;
PRAGMA user_version = 3;
