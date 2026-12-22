-- The project of a session that runs in another directory, such as a worktree.
ALTER TABLE sessions ADD COLUMN project BLOB;
PRAGMA user_version = 7;
