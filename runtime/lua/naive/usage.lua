local ui = require("naive.ui")
local json = naive.json
local timestamp = require("naive.timestamp")

local function window(minutes, fallback)
  if type(minutes) ~= "number" then return fallback end
  if minutes == 10080 then return "Weekly" end
  if minutes % 1440 == 0 then return (minutes // 1440) .. "d" end
  if minutes % 60 == 0 then return (minutes // 60) .. "h" end
  return minutes .. "m"
end

local function codex(result)
  local rows = {}
  local function add(limits, prefix)
    for _, key in ipairs({ "primary", "secondary" }) do
      local limit = limits[key]
      if type(limit) == "table" and type(limit.usedPercent) == "number" then
        local label = window(limit.windowDurationMins, key)
        rows[#rows + 1] = { label = prefix .. label, used = limit.usedPercent, reset = limit.resetsAt }
      end
    end
  end
  local main = result.rateLimits
  local main_id
  if type(main) == "table" then
    add(main, "")
    if #rows > 0 then main_id = type(main.limitId) == "string" and main.limitId or "codex" end
  end
  local by_id = result.rateLimitsByLimitId
  if type(by_id) == "table" then
    local ids = {}
    for id in pairs(by_id) do
      if id ~= main_id then ids[#ids + 1] = id end
    end
    table.sort(ids)
    for _, id in ipairs(ids) do
      local limits = by_id[id]
      add(limits, (type(limits.limitName) == "string" and limits.limitName or id) .. " ")
    end
  end
  return rows
end

local function claude(result)
  local rows, limits = {}, result.rate_limits
  if type(limits) ~= "table" then return rows end
  local function add(label, limit)
    if type(limit) == "table" and type(limit.utilization) == "number" then
      rows[#rows + 1] = { label = label, used = limit.utilization, reset = timestamp(limit.resets_at) }
    end
  end
  add("5h", limits.five_hour)
  add("Weekly", limits.seven_day)
  add("Weekly Opus", limits.seven_day_opus)
  add("Weekly Sonnet", limits.seven_day_sonnet)
  if type(limits.model_scoped) == "table" then
    for _, limit in ipairs(limits.model_scoped) do
      if type(limit.display_name) == "string" then add("Weekly " .. limit.display_name, limit) end
    end
  end
  return rows
end

local function antigravity(result)
  local rows = {}
  local data = result.command and result.command.data
  if not data or type(data.groups) ~= "table" then return rows end
  for _, group in ipairs(data.groups) do
    local heading = group.name
    for _, bucket in ipairs(group.buckets or {}) do
      local left = bucket.remaining_fraction
      if type(left) == "number" and type(bucket.window) == "string" then
        if type(heading) == "string" then
          rows[#rows + 1] = { text = heading }
          heading = nil
        end
        rows[#rows + 1] = {
          label = " " .. (bucket.window == "weekly" and "Weekly" or bucket.window),
          used = (1 - left) * 100,
          reset = timestamp(bucket.reset_time),
        }
      end
    end
  end
  return rows
end

local function opencode(result)
  local tokens = result.tokens
  if type(tokens) ~= "table" then return {} end
  local cache = tokens.cache or {}
  local count = tokens.input + tokens.output + (tokens.reasoning or 0) + (cache.read or 0) + (cache.write or 0)
  local text = ("%d tokens"):format(count)
  if type(result.cost) == "number" then text = text .. ("   $%.2f"):format(result.cost) end
  return { { text = text } }
end

local providers = {
  {
    name = "Codex", command = { "codex", "app-server" },
    stdin = true,
    start = function(process)
      process:write([[{"method":"initialize","id":1,"params":{"clientInfo":{"name":"naive","version":"1"}}}
]])
    end,
    parse = function(message, process)
      if message.id == 1 then
        if type(message.result) ~= "table" then return {} end
        process:write([[{"method":"initialized","params":{}}
{"method":"account/rateLimits/read","id":2}
]])
      end
      if message.id == 2 then
        if type(message.result) ~= "table" then return {} end
        return codex(message.result)
      end
    end,
  },
  {
    name = "Claude Code",
    command = {
      "claude", "-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose",
      "--no-session-persistence", "--strict-mcp-config", "--setting-sources", "user",
      "--settings", '{"disableAllHooks":true}',
    },
    stdin = [[{"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}
{"type":"control_request","request_id":"usage","request":{"subtype":"get_usage"}}
]],
    parse = function(message)
      local reply = message.response
      if message.type == "control_response" and reply.request_id == "usage" then
        if type(reply.response) ~= "table" then return {} end
        return claude(reply.response)
      end
    end,
  },
  {
    name = "Antigravity", command = { "agy", "usage", "--json" },
    parse = antigravity,
  },
  {
    name = "OpenCode", detail = "Today · local",
    command = { "opencode", "stats", "--days", "0", "--cost", "--json" },
    parse = opencode,
  },
}

local function fetch(provider)
  local state = { status = "Loading…" }
  local function receive(message)
    if state.rows or type(message) ~= "table" then return end
    local ok, rows = pcall(provider.parse, message, state.process)
    if ok and rows then
      state.rows = rows
      ui.redraw()
      state.status = #rows == 0 and "No limits reported" or nil
      if provider.stdin == true then state.process:close_stdin() end
    end
  end
  local opts = {
    cwd = os.getenv("HOME"), timeout = 12000,
    stdin = provider.stdin,
  }
  if provider.stdin then
    opts.on_stdout = function(lines)
      for _, line in ipairs(lines) do receive(json.decode(line)) end
    end
  end
  state.process = naive.system(provider.command, opts, function(result)
    state.process = nil
    if not provider.stdin and result.code == 0 then receive(json.decode(result.stdout)) end
    if not state.rows then
      state.status = "Unavailable · check CLI and sign-in"
      ui.redraw()
    end
  end)
  if provider.start then provider.start(state.process) end
  return state
end

local function meter(row, width)
  local left = 100 - math.max(0, math.min(100, row.used))
  local color = left <= 0 and "removed" or left <= 20 and "warning" or "accent"
  local column = math.max(8, math.min(18, width - 30))
  local label = naive.str.truncate(row.label, column - 1)
  local line = { ui.span("  " .. label .. (" "):rep(column - naive.str.width(label))) }
  local size = math.min(16, width - 52)
  if size >= 4 then
    local filled = math.floor(size * left / 100 + 0.5)
    line[#line + 1] = ui.span(("━"):rep(filled), color)
    line[#line + 1] = ui.span(("─"):rep(size - filled), "line")
  end
  line[#line + 1] = ui.span((" %3.0f%% left"):format(left), color, true)
  if type(row.reset) == "number" then
    local prefix = width >= 52 and "   Resets " or " ↻ "
    line[#line + 1] = ui.span(prefix .. os.date("%a %H:%M", row.reset), "muted")
  end
  return line
end

return function()
  local states, offset, last = {}, 0, 0
  local function stop()
    for _, state in ipairs(states) do
      if state.process then state.process:kill() end
    end
  end
  local function refresh()
    stop()
    offset = 0
    for i, provider in ipairs(providers) do states[i] = fetch(provider) end
  end
  local function close() stop() ui.close() end
  local function move(step) offset = math.max(0, math.min(last, offset + step)) end
  local function down() move(1) end
  local function up() move(-1) end
  refresh()
  ui.float {
    mode = "normal", on_close = stop,
    keys = { n = {
      q = close, ["<Esc>"] = close, r = refresh,
      j = down, k = up, ["<Down>"] = down, ["<Up>"] = up,
    } },
    render = function(ctx)
      local width = math.min(60, ui.cells(0.68, ctx.width))
      local lines = {}
      for i, provider in ipairs(providers) do
        if i > 1 then lines[#lines + 1] = {} end
        lines[#lines + 1] = {
          ui.span("  " .. provider.name, "info", true),
          ui.span("   " .. (provider.detail or "Account limits"), "muted"),
        }
        local state = states[i]
        if state.status then lines[#lines + 1] = { ui.span("  " .. state.status, "muted") } end
        for _, row in ipairs(state.rows or {}) do
          lines[#lines + 1] = row.text and { ui.span("  " .. row.text) } or meter(row, width)
        end
      end
      if ctx.height >= 24 then
        table.insert(lines, 1, {})
        lines[#lines + 1] = {}
      end
      local rows = 0
      for _, line in ipairs(lines) do
        local length = 0
        for _, span in ipairs(line) do length = length + naive.str.width(span.text) end
        rows = rows + math.max(1, math.ceil(length / math.max(1, width - 2)))
      end
      local height = math.min(ctx.height, rows + 2)
      last = rows + 2 - height
      return {
        width = width, height = height,
        view = ui.card {
          width = width, title = "Agent usage",
          hints = last > 0 and { { "r", "refresh" }, { "j/k", "scroll" }, { "Esc", "close" } }
            or { { "r", "refresh" }, { "Esc", "close" } },
          ui.text(lines, { wrap = true, offset = math.min(offset, last), on_scroll = move }),
        },
      }
    end,
  }
end
