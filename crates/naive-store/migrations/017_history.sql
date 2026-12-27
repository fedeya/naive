ALTER TABLE sessions ADD COLUMN history_complete INTEGER NOT NULL DEFAULT 0 CHECK (history_complete IN (0,1));
ALTER TABLE sessions ADD COLUMN backfill_next_seq INTEGER NOT NULL DEFAULT 0 CHECK (backfill_next_seq <= 0);
ALTER TABLE sessions ADD COLUMN backfill_cursor TEXT;

UPDATE sessions SET history_complete=1
WHERE active_conversation_id IS NULL
AND NOT EXISTS (SELECT 1 FROM conversation_segments WHERE session_id=sessions.id);

UPDATE sessions SET backfill_cursor=json_object(
    'segment', (SELECT count(*) FROM conversation_segments WHERE session_id=sessions.id),
    'segment_read', 0, 'end', activity, 'older', NULL, 'parked', json('{}')
) WHERE NOT deleted AND NOT history_complete;

CREATE TABLE turns (
    id INTEGER PRIMARY KEY,
    uuid BLOB NOT NULL UNIQUE CHECK (length(uuid) = 16),
    parent_turn_id INTEGER REFERENCES turns(id) ON DELETE SET NULL,
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    seq INTEGER NOT NULL,
    conversation_id INTEGER REFERENCES conversations(id),
    native_turn_id TEXT,
    prompt TEXT NOT NULL,
    handoff_context TEXT,
    origin_json TEXT,
    meta_json TEXT,
    status TEXT NOT NULL CHECK (status IN ('running','completed','interrupted','failed')),
    error TEXT,
    notice TEXT,
    started_at INTEGER,
    finished_at INTEGER,
    duration_ms INTEGER CHECK (duration_ms IS NULL OR duration_ms >= 0),
    superseded_at INTEGER
) STRICT;
CREATE INDEX idx_turns_session ON turns(session_id);
CREATE INDEX idx_turns_conversation ON turns(conversation_id);
CREATE INDEX idx_turns_parent ON turns(parent_turn_id);
CREATE UNIQUE INDEX idx_turns_session_active_seq ON turns(session_id, seq DESC) WHERE superseded_at IS NULL;

CREATE TABLE turn_items (
    turn_id INTEGER NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    created_at INTEGER,
    item_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    title TEXT NOT NULL,
    data_json TEXT,
    data_blob TEXT REFERENCES blobs(hash),
    text TEXT,
    text_blob TEXT REFERENCES blobs(hash),
    text_bytes INTEGER NOT NULL DEFAULT 0,
    truncated INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (turn_id, ordinal)
) STRICT;
CREATE INDEX idx_items_text_blob ON turn_items(text_blob) WHERE text_blob IS NOT NULL;
CREATE INDEX idx_items_data_blob ON turn_items(data_blob) WHERE data_blob IS NOT NULL;

CREATE TABLE blobs (
    hash TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    bytes INTEGER NOT NULL CHECK (bytes >= 0),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE turn_blobs (
    turn_id INTEGER NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    hash TEXT NOT NULL REFERENCES blobs(hash),
    PRIMARY KEY (turn_id, hash)
) STRICT;
CREATE INDEX idx_turn_blobs_hash ON turn_blobs(hash);

PRAGMA user_version = 17;
