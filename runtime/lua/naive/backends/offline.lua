local worker = naive --[[@as Naive.Worker]]
local locate = require("naive.backends.locate")

return {
  capabilities = { history = true },
  connect = function()
    local files, logs = {}, {}
    local images = require("naive.backends.images")
    worker.message_data = function(text, cwd) return images.message(text, cwd, false) end
    return {
      submit = function() error("Local session previews cannot submit") end,
      history = function(id, done, cursor, limit, cwd)
        local provider = worker.threads[id]
        if not provider then return done(nil, "Only the selected session has history") end
        assert(id:match("^[%w-]+$"), "Invalid thread ID")
        if provider == "claude" then
          files[id] = files[id] or locate.claude(id, true)
          assert(files[id], "Local Claude Code transcript not found")
          return done(require("naive.backends.claude.history").read(files[id], cursor, limit))
        end
        assert(provider == "codex", "No offline reader for " .. provider)
        local history = require("naive.backends.codex.history")
        logs[id] = logs[id] or history.rollout(id)
        history.offline(logs[id], done, cursor, limit, cwd)
      end,
    }
  end,
}
