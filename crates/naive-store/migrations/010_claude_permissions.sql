-- Claude Code sessions now use the permission names that Codex already had. An
-- unknown name would fall back to the defaults, which may allow more.
UPDATE sessions SET options = json_set(options, '$.permissions',
    CASE json_extract(options, '$.permissions')
        WHEN 'manual' THEN 'read-only'
        WHEN 'acceptEdits' THEN 'workspace'
        ELSE 'full'
    END)
WHERE json_extract(options, '$.permissions') IN ('manual', 'acceptEdits', 'bypassPermissions')
  -- Without a conversation or a chosen backend, the default one is not known here.
  AND COALESCE((SELECT provider FROM conversations WHERE id = active_conversation_id), backend, 'claude') = 'claude';
PRAGMA user_version = 10;
