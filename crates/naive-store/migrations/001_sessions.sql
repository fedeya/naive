-- The session survives a change of provider or conversation.
CREATE TABLE sessions (
    id INTEGER PRIMARY KEY CHECK (id >= 0),
    directory BLOB NOT NULL,
    draft TEXT NOT NULL,
    active_conversation_id INTEGER,
    anchor_turn INTEGER,
    anchor_item INTEGER,
    anchor_offset INTEGER,
    CHECK ((anchor_turn IS NULL) = (anchor_item IS NULL)
       AND (anchor_turn IS NULL) = (anchor_offset IS NULL)),
    FOREIGN KEY (id, active_conversation_id) REFERENCES conversations(session_id, id)
) STRICT;

CREATE TABLE conversations (
    id INTEGER PRIMARY KEY,
    session_id INTEGER NOT NULL REFERENCES sessions(id),
    provider TEXT NOT NULL CHECK (length(provider) > 0),
    native_id TEXT NOT NULL CHECK (length(native_id) > 0),
    UNIQUE (session_id, id),
    UNIQUE (provider, native_id)
) STRICT;

CREATE TABLE navigation (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    active INTEGER REFERENCES sessions(id),
    previous INTEGER REFERENCES sessions(id)
) STRICT;

INSERT INTO navigation(singleton) VALUES (1);
PRAGMA user_version = 1;
