-- Codex lists its own threads. By default that leaves out subagents and
-- archived threads.
local json = naive.json

---@type Naive.Importer
return {
  name = "Codex",
  list = function(done)
    local items, process, failure, finished = {}, nil, nil, false
    local function page(cursor)
      process:write(json.encode({
        method = "thread/list", id = 2,
        params = { limit = 100, sortKey = "updated_at", cursor = cursor },
      }) .. "\n")
    end
    local function receive(message)
      if type(message) ~= "table" or finished then return end
      if message.error and message.id then
        failure, finished = "Codex rejected the request", true
        return process:close_stdin()
      end
      if message.id == 1 then
        process:write('{"method":"initialized","params":{}}\n')
        page()
      elseif message.id == 2 then
        for _, thread in ipairs(message.result.data) do
          items[#items + 1] = {
            backend = "codex", id = thread.id, cwd = thread.cwd, updated = thread.updatedAt,
            title = type(thread.name) == "string" and thread.name or thread.preview,
            hidden = type(thread.parentThreadId) == "string",
          }
        end
        local cursor = message.result.nextCursor
        if type(cursor) == "string" then return page(cursor) end
        finished = true
        process:close_stdin()
      end
    end
    process = naive.system({ "codex", "app-server" }, {
      cwd = os.getenv("HOME"), stdin = true, timeout = 15000,
      on_stdout = function(lines)
        for _, line in ipairs(lines) do receive(json.decode(line)) end
      end,
    }, function(result)
      if finished and not failure then return done(items) end
      done(nil, failure or result.error or "Codex stopped before listing its threads")
    end)
    process:write(json.encode({
      method = "initialize", id = 1, params = { clientInfo = { name = "naive", version = "1" } },
    }) .. "\n")
  end,
}
