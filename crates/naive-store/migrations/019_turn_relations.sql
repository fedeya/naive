CREATE TABLE turn_relations (
    id INTEGER PRIMARY KEY,
    from_turn_id INTEGER NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    to_turn_id INTEGER NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind != ''),
    data_json TEXT,
    created_at INTEGER NOT NULL,
    UNIQUE (from_turn_id, to_turn_id, kind)
) STRICT;
CREATE INDEX idx_turn_relations_from ON turn_relations(from_turn_id, kind);
CREATE INDEX idx_turn_relations_to ON turn_relations(to_turn_id, kind);

PRAGMA user_version = 19;
