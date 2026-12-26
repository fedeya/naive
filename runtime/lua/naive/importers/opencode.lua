-- The same private API that reads OpenCode's history also lists its sessions.
local json = naive.json

local function encode(value)
  return (value:gsub("[^%w_.~-]", function(c) return ("%%%02X"):format(c:byte()) end))
end

---@type Naive.Importer
return {
  name = "OpenCode",
  list = function(done)
    local items, seen = {}, {}
    local function page(cursor)
      local query = cursor and "cursor=" .. encode(cursor) or "order=desc"
      naive.system({ "opencode", "api", "GET", "/api/session?" .. query .. "&limit=100", "--standalone" }, {
        cwd = os.getenv("HOME"), timeout = 15000,
      }, function(result)
        local response = result.code == 0 and json.decode(result.stdout)
        if type(response) ~= "table" or not json.is_array(response.data) then
          return done(nil, result.error or "OpenCode could not list its sessions")
        end
        for _, session in ipairs(response.data) do
          if type(session) == "table" then
            local location = type(session.location) == "table" and session.location or {}
            local time = type(session.time) == "table" and session.time or {}
            items[#items + 1] = {
              backend = "opencode", id = session.id, title = session.title, cwd = location.directory,
              updated = type(time.updated) == "number" and time.updated // 1000 or nil,
              hidden = type(session.parentID) == "string" or type(time.archived) == "number",
            }
          end
        end
        local next_cursor = type(response.cursor) == "table" and response.cursor.next
        if type(next_cursor) ~= "string" or seen[next_cursor] or #response.data == 0 then return done(items) end
        seen[next_cursor] = true
        page(next_cursor)
      end)
    end
    page()
  end,
}
