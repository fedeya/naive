CREATE VIRTUAL TABLE turns_fts USING fts5(prompt, body, tokenize='unicode61 remove_diacritics 2');

INSERT INTO turns_fts(rowid, prompt, body)
SELECT t.id, substr(t.prompt, 1, 16384), coalesce((
    SELECT substr(group_concat(text, char(10) ORDER BY ordinal), 1, 16384)
    FROM turn_items
    WHERE turn_id=t.id AND text IS NOT NULL
      AND (kind='message' OR (kind='prompt' AND status='completed'))
), '')
FROM turns t WHERE status!='running' AND superseded_at IS NULL;

CREATE TRIGGER turns_fts_supersede AFTER UPDATE OF superseded_at ON turns
WHEN NEW.superseded_at IS NOT NULL
BEGIN
    DELETE FROM turns_fts WHERE rowid=OLD.id;
END;

CREATE TRIGGER turns_fts_delete AFTER DELETE ON turns
BEGIN
    DELETE FROM turns_fts WHERE rowid=OLD.id;
END;

PRAGMA user_version = 18;
