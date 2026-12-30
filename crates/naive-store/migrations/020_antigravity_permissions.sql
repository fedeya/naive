-- Antigravity modes now live under permissions, matching Claude Code. Preserve
-- saved restrictions before removing the legacy mode key.
UPDATE sessions
SET options = json_remove(
    CASE
        WHEN COALESCE(json_extract(options, '$.permissions'), 'default') = 'default'
             AND json_extract(options, '$.mode') IN ('accept-edits', 'plan', 'auto')
        THEN json_set(
            options,
            '$.permissions',
            CASE json_extract(options, '$.mode')
                WHEN 'accept-edits' THEN 'workspace'
                WHEN 'plan' THEN 'plan'
                ELSE 'auto'
            END
        )
        ELSE options
    END,
    '$.mode'
)
WHERE json_extract(options, '$.mode') IN ('default', 'current', 'accept-edits', 'plan', 'auto')
  AND (
      COALESCE(
          backend,
          (SELECT provider FROM conversations WHERE id = active_conversation_id)
      ) = 'antigravity'
      OR (
          backend IS NULL
          AND active_conversation_id IS NULL
          AND json_extract(options, '$.mode') IN ('accept-edits', 'auto')
      )
  );

UPDATE sessions
SET provider_options = json_remove(
    CASE
        WHEN COALESCE(json_extract(provider_options, '$.antigravity.permissions'), 'default') = 'default'
             AND json_extract(provider_options, '$.antigravity.mode') IN ('accept-edits', 'plan', 'auto')
        THEN json_set(
            provider_options,
            '$.antigravity.permissions',
            CASE json_extract(provider_options, '$.antigravity.mode')
                WHEN 'accept-edits' THEN 'workspace'
                WHEN 'plan' THEN 'plan'
                ELSE 'auto'
            END
        )
        ELSE provider_options
    END,
    '$.antigravity.mode'
)
WHERE json_extract(provider_options, '$.antigravity.mode') IN ('default', 'current', 'accept-edits', 'plan', 'auto');

PRAGMA user_version = 20;
