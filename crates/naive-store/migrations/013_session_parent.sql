-- Existing rows receive UUIDv7 values in the same migration transaction.
ALTER TABLE sessions ADD COLUMN uuid BLOB CHECK (length(uuid) = 16);
CREATE UNIQUE INDEX sessions_uuid ON sessions(uuid);
ALTER TABLE sessions ADD COLUMN parent_uuid BLOB REFERENCES sessions(uuid) CHECK (parent_uuid <> uuid);
PRAGMA user_version = 13;
