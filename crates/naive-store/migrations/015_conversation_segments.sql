-- A native conversation may appear repeatedly in one chronological transcript.
CREATE TABLE conversation_segments (
    session_id INTEGER NOT NULL,
    position INTEGER NOT NULL,
    conversation_id INTEGER NOT NULL,
    end_activity INTEGER NOT NULL CHECK (end_activity >= 0),
    PRIMARY KEY (session_id, position),
    FOREIGN KEY (session_id, conversation_id) REFERENCES conversations(session_id, id)
) STRICT;

ALTER TABLE sessions ADD COLUMN provider_options TEXT NOT NULL DEFAULT '{}';
PRAGMA user_version = 15;
