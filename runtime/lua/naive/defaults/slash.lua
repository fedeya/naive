local agents = require("naive.sources.agents")
local side = require("naive.side")
local scope = naive.scope("defaults.slash", { clear = true })

---@param ctx Naive.SlashDiscoveryContext
---@param done fun(commands?: table[])
local function discover_claude(ctx, done)
  local init = naive.json.encode {
    type = "control_request",
    request_id = "init",
    request = { subtype = "initialize" },
  } .. "\n"
  naive.host.system({
    "claude",
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--no-session-persistence",
    "--strict-mcp-config",
    "--setting-sources",
    "user,project,local",
    "--settings",
    '{"disableAllHooks":true}',
  }, {
    cwd = ctx.cwd,
    host = ctx.host,
    stdin = init,
    timeout = 10000,
  }, function(result)
    if result.error or type(result.stdout) ~= "string" or result.stdout == "" then
      return done(nil)
    end
    for line in result.stdout:gmatch("[^\r\n]+") do
      local ok, msg = pcall(naive.json.decode, line)
      if ok and type(msg) == "table" and msg.type == "control_response" and type(msg.response) == "table" then
        local payload = msg.response.response
        if type(payload) == "table" and type(payload.commands) == "table" then
          return done(payload.commands)
        end
      end
    end
    done(nil)
  end)
end

scope:defer(naive.slash.add("side", side.run_side, {
  desc = "Open a side chat with an optional question",
  args = "optional",
}))

scope:defer(naive.slash.add("spawn", side.run_spawn, {
  desc = "Start a background task",
  hint = "<agent[:model]> <task>",
  args = true,
  complete = agents.spawn,
}))

scope:defer(naive.slash.provider("claude", discover_claude))
