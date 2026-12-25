-- T3 Code runs other agents. Each thread points to the conversation that the
-- agent keeps, so importing one never copies messages out of this database.
local json = naive.json

local backends = { codex = "codex", claudeAgent = "claude", opencode = "opencode" }

-- Threads that T3 Code hides still name their conversation, so that the
-- agent's own list does not offer it.
local query = [[
SELECT p.driver, json_extract(p.payload_json, '$.nativeThreadRef.nativeId') AS id, t.title,
  json_extract(t.payload_json, '$.worktreePath') AS worktree, r.workspace_root AS root,
  CAST(strftime('%s', t.updated_at) AS INTEGER) AS updated,
  json_extract(t.payload_json, '$.settledOverride') IS 'settled' AS settled,
  t.deleted_at IS NOT NULL OR t.archived_at IS NOT NULL
    OR json_extract(t.payload_json, '$.lineage.relationshipToParent') IS 'subagent' AS hidden
FROM orchestration_v2_projection_threads t
JOIN orchestration_v2_projection_provider_threads p ON p.provider_thread_id = t.active_provider_thread_id
LEFT JOIN projection_projects r ON r.project_id = t.project_id
WHERE id IS NOT NULL
]]

---@type Naive.Importer
return {
  name = "T3 Code",
  list = function(done)
    local home = os.getenv("T3CODE_HOME")
    if not home or home == "" then home = (os.getenv("HOME") or "") .. "/.t3" end
    local path = home .. "/userdata/statev2.sqlite"
    local file = io.open(path, "rb")
    if not file then return done({}) end
    file:close()
    naive.system({ "sqlite3", "-readonly", "-json", path, query }, { cwd = "/", timeout = 10000 }, function(result)
      if result.code ~= 0 then
        return done(nil, "T3 Code needs sqlite3 and a database this version can read")
      end
      -- The command prints nothing at all without rows.
      local rows = result.stdout:find("%S") and json.decode(result.stdout) or {}
      local items = {}
      for _, row in ipairs(rows) do
        local function text(value) return type(value) == "string" and value or nil end
        if backends[row.driver] then
          items[#items + 1] = {
            backend = backends[row.driver], id = row.id, title = text(row.title),
            cwd = text(row.worktree) or text(row.root), project = text(row.root),
            updated = row.updated, stage = row.settled == 1 and "settled" or nil, hidden = row.hidden == 1,
          }
        end
      end
      done(items)
    end)
  end,
}
