-- Tokens in the active conversation and in the window of its model, as last
-- reported. Both are NULL until the agent reports them.
ALTER TABLE sessions ADD COLUMN context_used INTEGER CHECK (context_used >= 0);
ALTER TABLE sessions ADD COLUMN context_limit INTEGER CHECK (context_limit > 0);
PRAGMA user_version = 16;
