-- Claude Code has no command that lists sessions. Its files can be very large,
-- so read the first prompt and the end, where it repeats the current title.
local json = naive.json
local timestamp = require("naive.timestamp")

local script = [[
export LC_ALL=C
for f in "${CLAUDE_CONFIG_DIR:-$HOME/.claude}"/projects/*/*.jsonl; do
  [ -f "$f" ] || continue
  id=${f##*/}
  printf 'session\t%s\n' "${id%.jsonl}"
  grep -m 1 '"type":"user"' "$f"
  tail -c 65536 "$f" | awk '
    index($0, "{\"type\":\"custom-title\"") == 1 { custom = $0 }
    index($0, "{\"type\":\"ai-title\"") == 1 { ai = $0 }
    match($0, /"timestamp":"20[^"]*"/) { time = substr($0, RSTART + 13, RLENGTH - 14) }
    END {
      if (ai != "") print ai
      if (custom != "") print custom
      if (time != "") print "time\t" time
    }'
done
exit 0
]]

local function prompt(message)
  local content = type(message) == "table" and message.content
  if type(content) == "string" then return content end
  for _, block in ipairs(type(content) == "table" and content or {}) do
    if type(block) == "table" and block.type == "text" then return block.text end
  end
end

---@type Naive.Importer
return {
  name = "Claude Code",
  list = function(done)
    local items, item = {}, nil
    naive.system({ "sh", "-c", script }, {
      cwd = os.getenv("HOME"), timeout = 20000,
      on_stdout = function(lines)
        for _, line in ipairs(lines) do
          local id = line:match("^session\t(.+)$")
          if id then
            -- Naive can only read files named after a session ID.
            item = id:find("^[%w-]+$") and { backend = "claude", id = id } or nil
            items[#items + 1] = item
          elseif item and line:find("^time\t") then
            item.updated = timestamp(line:sub(6))
          elseif item then
            local entry = json.decode(line)
            if type(entry) == "table" and entry.type == "user" then
              item.cwd = entry.cwd
              -- Scripts and other hosts run these. Nobody typed in them.
              item.hidden = type(entry.entrypoint) == "string" and entry.entrypoint:find("^sdk") ~= nil
              if not entry.isMeta then item.title = prompt(entry.message) end
            elseif type(entry) == "table" then
              item.title = entry.customTitle or entry.aiTitle or item.title
            end
          end
        end
      end,
    }, function(result)
      if result.code ~= 0 then return done(nil, result.error or "Could not read Claude Code sessions") end
      done(items)
    end)
  end,
}
