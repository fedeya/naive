-- Codex lists its own threads. By default that leaves out subagents and
-- archived threads.
local json = naive.json

---@type Naive.Importer
return {
  name = "Codex",
  list = function(done)
    local items, seen, process, failure, finished = {}, {}, nil, nil, false
    local function page(cursor)
      process:write(json.encode({
        method = "thread/list", id = 2,
        params = { limit = 100, sortKey = "updated_at", cursor = cursor },
      }) .. "\n")
    end
    local function receive(message)
      if type(message) ~= "table" or finished then return end
      local function fail(reason)
        failure, finished = reason, true
        process:close_stdin()
      end
      if message.error and message.id then return fail("Codex rejected the request") end
      if message.id == 1 then
        process:write('{"method":"initialized","params":{}}\n')
        page()
      elseif message.id == 2 then
        local result = message.result
        if type(result) ~= "table" or not json.is_array(result.data) then
          return fail("Codex returned an invalid list")
        end
        for _, thread in ipairs(result.data) do
          if type(thread) == "table" then
            items[#items + 1] = {
              backend = "codex", id = thread.id, cwd = thread.cwd, updated = thread.updatedAt,
              title = type(thread.name) == "string" and thread.name or thread.preview,
              hidden = type(thread.parentThreadId) == "string",
            }
          end
        end
        local cursor = result.nextCursor
        if type(cursor) == "string" then
          if seen[cursor] then return fail("Codex repeated a page") end
          seen[cursor] = true
          return page(cursor)
        end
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
