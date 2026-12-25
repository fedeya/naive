-- Follow sessions from a phone or another computer. `naive web` draws the pages
-- and checks devices. What they show and what they may do is decided here.
local conversation = require("naive.conversation")
local projects = require("naive.projects")
local questions = require("naive.ui.questions")
local ui = require("naive.ui")
local color = require("naive.ui.color")
local theme = require("naive.ui.theme")

local M = {
  port = 4280,
  -- How much of a conversation to send.
  turns = 20, items = 400,
  -- Sessions without news to list.
  recent = 40,
}

---@type Naive.Process?, string?
local process, address
-- What somebody has on screen, and the last version sent of each part.
local watched, sent = { list = false, sessions = {} }, {}
local revisions, loading, listed = {}, {}, 0
local pairing
local tick

local function send(message)
  if process then process:write(naive.json.encode(message) .. "\n") end
end

-- Nothing changes most of the time, so compare before writing.
local function publish(key, message)
  local text = naive.json.encode(message)
  if sent[key] == text then return end
  sent[key] = text
  process:write(text .. "\n")
end

local function find(uuid)
  local open
  for _, session in ipairs(naive.sessions.list()) do
    if session.uuid == uuid then open = session end
  end
  for _, session in ipairs(open and naive.sessions.list({ writable = true }) or {}) do
    if session.uuid == uuid then return session, true end
  end
  return open, false
end

local function one_line(text)
  return (text:gsub("[%s%c]+", " "))
end

local function age(session)
  if session.updated_at == 0 then return "" end
  local minutes = math.max(0, os.time() - session.updated_at // 1000000) // 60
  if minutes < 1 then return "now" end
  if minutes < 60 then return minutes .. "m" end
  if minutes < 60 * 24 then return minutes // 60 .. "h" end
  return minutes // (60 * 24) .. "d"
end

---Where each color of the pages comes from.
---@type table<string, {[1]: string, [2]: "fg"|"bg"}>
M.colors = {
  base = { "base", "bg" }, panel = { "panel", "bg" }, surface = { "surface", "bg" }, selection = { "selection", "bg" },
  border = { "border", "fg" }, text = { "text", "fg" }, muted = { "muted", "fg" }, accent = { "accent", "fg" },
  special = { "special", "fg" }, info = { "info", "fg" }, success = { "success", "fg" },
  warning = { "warning", "fg" }, error = { "error", "fg" },
  prompt = { "prompt", "bg" }, composer = { "composer", "bg" }, code = { "code", "bg" },
  heading = { "markdown.heading", "fg" }, literal = { "markdown.code", "fg" }, link = { "markdown.link", "fg" },
  tool = { "tool.name", "fg" }, comment = { "syntax.comment", "fg" }, keyword = { "syntax.keyword", "fg" },
  func = { "syntax.function", "fg" }, string = { "syntax.string", "fg" }, number = { "syntax.number", "fg" },
  type = { "syntax.type", "fg" },
}

---The current colorscheme.
function M.theme()
  local colors = {}
  for name, source in pairs(M.colors) do
    colors[name] = (theme.get(source[1]) or {})[source[2]]
  end
  local r, g, b = color.rgb(colors.base)
  return { type = "theme", light = r + g + b > 382, colors = colors }
end

---@type table<Naive.Status, string> States worth a word next to the title.
M.status = {
  needs_input = "Needs you", working = "Working", sending = "Sending", preparing = "Preparing", error = "Failed",
}

local function pending(id)
  local turns = naive.sessions.turns(id, { last = 1, items = 0 })
  return turns and turns[1] and turns[1].requests or {}
end

---@param session Naive.Session
function M.mark(session)
  local icon = conversation.icon(session)
  return { text = icon.text, tone = icon.style, busy = session.busy and session.status ~= "needs_input" }
end

---@param session Naive.Session
function M.entry(session)
  local request = session.status == "needs_input" and pending(session.id)[1]
  local text = request and one_line(request.description or "")
  return {
    id = session.uuid, title = one_line(conversation.title(session)),
    detail = one_line(projects.label(session) .. " · " .. conversation.agent_label(session)),
    -- Enough to decide which one to open first.
    note = request and naive.str.truncate(text ~= "" and text or one_line(request.title), 200) or nil,
    time = age(session), mark = M.mark(session), unread = session.unread,
  }
end

---Choose which sessions to list, and in which order.
---@param sessions Naive.Session[]
---@return {title: string, sessions: Naive.Session[]}[]
function M.groups(sessions)
  local waiting, working, recent = {}, {}, {}
  table.sort(sessions, require("naive.sessions").by_activity)
  for _, session in ipairs(sessions) do
    if session.status == "needs_input" then
      waiting[#waiting + 1] = session
    elseif session.busy then
      working[#working + 1] = session
    elseif session.stage ~= "settled" and (session.saved or session.finished) and #recent < M.recent then
      recent[#recent + 1] = session
    end
  end
  return {
    { title = "Needs you", sessions = waiting },
    { title = "Working", sessions = working },
    { title = "Recent", sessions = recent },
  }
end

local problems = { failed = "error", declined = "warning", interrupted = "warning" }

---Turn the items of a turn into messages and folded activity.
---@param turn Naive.Turn
function M.blocks(turn)
  local blocks, fold = {}, nil
  for _, item in ipairs(turn.items) do
    if item.kind == "message" or item.kind == "prompt" then
      fold = nil
      if item.text and item.text:find("%S") then
        local text = item.kind == "prompt" and "> " .. item.text:gsub("\n", "\n> ") or item.text
        blocks[#blocks + 1] = { kind = "message", id = item.id, text = text }
      end
    elseif item.kind ~= "thinking" or item.status == "running" then
      if not fold then
        fold = { kind = "fold", id = item.id, count = "", tone = "", busy = false, lines = {} }
        blocks[#blocks + 1] = fold
      end
      -- Adapters align the argument with several spaces after the tool.
      local name, text = item.title:match("^(%S+)%s%s+(.*)$")
      text = naive.str.truncate(one_line(text or item.title), 400)
      local tone = problems[item.status] or ""
      fold.lines[#fold.lines + 1] = { name = name or "", text = text, tone = tone }
      -- A failure stays visible while its group is closed.
      if tone ~= "" and fold.tone ~= "error" then fold.tone, fold.count = tone, item.status end
      if tone == "" and fold.tone == "" and #fold.lines > 1 then fold.count = #fold.lines .. " steps" end
      fold.busy = item.status == "running"
    end
  end
  return blocks
end

---@type table<string, string[]> What to say below a turn, and its color.
local notes = {
  queued = { "Queued" }, sending = { "Sending", "info" }, working = { "Working", "info" },
  interrupted = { "Interrupted", "warning" },
}

---@param item Naive.Request
function M.request(item)
  local request = { id = item.turn .. "/" .. item.id, title = item.title, body = item.description, busy = item.responding }
  if item.kind == "question" then
    request.title, request.body, request.questions = "Question", "", {}
    for i, page in ipairs((questions.pages(item))) do
      local options = {}
      for j, option in ipairs(page.options) do
        options[j] = { label = option.label, detail = option.detail or "" }
      end
      request.questions[i] = { title = page.title, options = options, write = page.write ~= nil }
    end
  else
    request.buttons = {}
    for i, action in ipairs(item.actions) do
      request.buttons[i] = { id = action.id, label = action.label, detail = action.detail or "" }
    end
  end
  return request
end

---Why a message cannot be sent now, or nil.
---@param session Naive.Session
---@param writable boolean
function M.blocked(session, writable)
  if not writable then return "Another Naive window is using this session" end
  if session.busy then
    if not session.steerable then return "The agent is busy. Stop it or wait until it finishes." end
  elseif not session.saved then
    return "Send the first message from the terminal"
  end
end

---@param session Naive.Session
---@param writable boolean
function M.session(session, writable)
  local entry = M.entry(session)
  local view = {
    type = "session", id = session.uuid, title = entry.title, detail = one_line(projects.label(session)),
    mark = entry.mark, status = M.status[session.status] or "",
    agent = one_line(conversation.agent_label(session)), blocked = M.blocked(session, writable),
    interruptible = session.busy and writable, turns = {}, requests = {},
  }
  local turns, reason = naive.sessions.turns(session.id, { last = M.turns, items = M.items })
  if not turns then
    view.notice = reason and reason ~= "loading" and reason or "Loading…"
    return view
  end
  if #turns == 0 then view.notice = "No messages yet" end
  for i, turn in ipairs(turns) do
    local note = turn.error and { turn.error, "error" } or notes[turn.status] or {}
    local requests = turn.requests or {}
    -- The request itself says what happens next.
    if turn.status == "working" and #requests > 0 then note = {} end
    view.turns[i] = {
      id = turn.index, prompt = turn.prompt, blocks = M.blocks(turn),
      note = note[1], tone = note[2] or "", busy = turn.status == "working" or turn.status == "sending",
    }
    for _, item in ipairs(requests) do view.requests[#view.requests + 1] = M.request(item) end
  end
  return view
end

-- Send what changed for whoever is looking. Agents write many times per second,
-- and a page needs only a few of those versions.
local function update()
  if not process then return end
  local changed = os.time() ~= listed
  for uuid, id in pairs(watched.sessions) do
    changed = changed or not id or naive.sessions.revision(id) ~= revisions[uuid]
  end
  if not changed then return end
  listed = os.time()
  publish("theme", M.theme())
  local sessions, writable, known = naive.sessions.list(), {}, {}
  for _, session in ipairs(naive.sessions.list({ writable = true })) do writable[session.id] = true end
  for _, session in ipairs(sessions) do
    local uuid = session.uuid
    if watched.sessions[uuid] ~= nil then
      known[uuid], watched.sessions[uuid] = true, session.id
      revisions[uuid] = naive.sessions.revision(session.id)
      local turns, reason = naive.sessions.turns(session.id, { last = 1, items = 0 })
      if not turns and not reason and not loading[uuid] and session.saved then
        loading[uuid] = true
        naive.defer(0, function() naive.sessions.load(session.id, function() loading[uuid] = nil end) end, true)
      end
      publish(uuid, M.session(session, writable[session.id] or false))
    end
  end
  for uuid in pairs(watched.sessions) do
    if not known[uuid] then
      publish(uuid, { type = "session", id = uuid, title = "Session", notice = "This session no longer exists",
        blocked = "This session no longer exists" })
    end
  end
  if watched.list then
    local groups = {}
    for _, group in ipairs(M.groups(sessions)) do
      local entries = {}
      for i, session in ipairs(group.sessions) do entries[i] = M.entry(session) end
      if #entries > 0 then groups[#groups + 1] = { title = group.title, sessions = entries } end
    end
    publish("list", { type = "sessions", groups = groups })
  end
end

function tick()
  if not process then return end
  local busy = watched.list or next(watched.sessions) ~= nil
  -- The timer also keeps a detached workspace open for devices to connect.
  naive.defer(busy and 150 or 60000, tick, true)
  if busy then update() end
end

---Perform what a device asked for. Raise an error to refuse.
---@param session Naive.Session
---@param writable boolean
---@param event table
function M.act(session, writable, event)
  local reason = M.blocked(session, writable)
  if event.action == "send" then
    if reason then error(reason, 0) end
    assert(event.text:find("%S"), "Write a message first")
    if session.busy then return naive.sessions.steer(session.id, event.text) end
    if not naive.sessions.turns(session.id, { last = 1, items = 0 }) then error("The conversation is still loading", 0) end
    return naive.sessions.follow_up(session.id, event.text)
  end
  if not writable then error(reason, 0) end
  if event.action == "interrupt" then
    if not naive.sessions.interrupt(session.id) then error("Nothing to stop", 0) end
    return
  end
  for _, item in ipairs(pending(session.id)) do
    if item.turn .. "/" .. item.id == event.item and not item.responding then
      if event.action == "press" then
        for _, action in ipairs(item.actions) do
          if action.id == event.button then return naive.requests.respond(item, action.id) end
        end
      elseif event.action == "answer" and item.kind == "question" then
        local pages, skip = questions.pages(item)
        local values = {}
        for i, page in ipairs(pages) do
          local answer = event.answers[i] or {}
          if page.write and (answer.text or ""):find("%S") then values[i] = answer.text
          elseif page.options[answer.choice] then values[i] = answer.choice
          elseif skip then values[i] = false
          else error("Answer every question", 0) end
        end
        return questions.respond(item, values)
      end
    end
  end
  error("Someone already answered this request", 0)
end

local function perform(event)
  local session, writable = find(event.session)
  local ok, reason = pcall(function()
    if not session then error("This session no longer exists", 0) end
    M.act(session, writable, event)
  end)
  send({ type = "result", request = event.request, error = not ok and tostring(reason) or nil })
end

local handlers = {}
function handlers.ready(event)
  address = event.address
  publish("theme", M.theme())
end
function handlers.watch(event)
  watched = { list = event.list, sessions = {} }
  for _, uuid in ipairs(event.sessions) do watched.sessions[uuid] = false end
  -- Whoever just arrived has nothing yet.
  sent, listed = {}, 0
  tick()
end
function handlers.action(event)
  -- Each request to the host needs an action of its own.
  naive.defer(0, function()
    perform(event)
    listed = 0
  end, true)
end
function handlers.paired(event)
  if pairing and ui.is_open(pairing) then ui.close() end
  naive.notify(event.device.name .. " is paired", { kind = "success" })
end

local waiting = {}
local function ask(message, reply)
  waiting[reply] = waiting[reply] or {}
  return naive.task.wait(function(done)
    table.insert(waiting[reply], done)
    send(message)
  end)
end

local function receive(line)
  local event = naive.json.decode(line)
  if type(event) ~= "table" then return end
  local queue = waiting[event.type]
  local done = queue and table.remove(queue, 1)
  if done then return done(event) end
  if handlers[event.type] then handlers[event.type](event) end
end

---@return boolean
function M.running() return process ~= nil end

function M.stop()
  if process then process:kill() end
  process, address, sent, watched, waiting = nil, nil, {}, { list = false, sessions = {} }, {}
end

function M.start()
  if process then return end
  if not naive.executable then return naive.notify("Cannot find the Naive executable") end
  local problem
  local started
  started = naive.system({ naive.executable, "web", "--port", tostring(M.port) }, {
    cwd = "/", stdin = true, service = true,
    on_stdout = function(lines)
      if process ~= started then return end
      for _, line in ipairs(lines) do
        naive.defer(0, function() if process == started then receive(line) end end, true)
      end
    end,
    on_stderr = function(lines) problem = lines[#lines] or problem end,
  }, function(result)
    if process ~= started then return end
    M.stop()
    naive.notify("Web stopped · " .. (result.error or problem or "exit " .. tostring(result.code)), { kind = "error" })
  end)
  process = started
  tick()
end

local function tailscale(...)
  local result = naive.system({ "tailscale", ... }, { cwd = "/", timeout = 15000 })
  if result.error or result.code ~= 0 then
    return nil, one_line(result.error or (result.stderr ~= "" and result.stderr or result.stdout))
  end
  return result.stdout
end

---The address on your Tailscale network, if it already leads here.
local function shared()
  local text = tailscale("serve", "status", "--json")
  local status = text and naive.json.decode(text)
  for host, site in pairs(type(status) == "table" and status.Web or {}) do
    local root = (site.Handlers or {})["/"]
    if root and root.Proxy == "http://127.0.0.1:" .. M.port then return "https://" .. host end
  end
end

---Make the pages reachable. Replace it to use another tunnel, and return its URL.
---@return string? url
---@return string? reason
function M.share()
  local url = shared()
  if url then return url end
  -- One port of its own leaves other services on this computer alone.
  local _, reason = tailscale("serve", "--bg", "--https=" .. M.port, "http://127.0.0.1:" .. M.port)
  if reason then return nil, reason end
  return shared()
end

function M.unshare()
  if not shared() then return naive.notify("Not shared over Tailscale") end
  local _, reason = tailscale("serve", "--https=" .. M.port, "off")
  naive.notify(reason or "No longer shared over Tailscale")
end

local function show(event)
  local lines = {}
  for i, row in ipairs(event.qr) do
    lines[i] = { ui.span(row) }
    lines[i].background = "web.qr"
  end
  local size = naive.str.width(event.qr[1])
  pairing = {
    keys = { n = {
      ["<Esc>"] = ui.close, q = ui.close,
      y = function()
        naive.clipboard.write(event.url)
        naive.notify("Link copied")
      end,
    } },
    mode = "normal",
    render = function(ctx)
      local fits = #lines + 8 <= ctx.height and size + 4 <= ctx.width
      local width = math.min(ctx.width, fits and size + 4 or 64)
      local note = fits and "Scan the code, or press y to copy the link." or "Press y to copy the link and open it there."
      return {
        width = width, height = fits and #lines + 7 or 7,
        view = ui.frame {
          ui.column {
            fits and ui.row { ui.text("", { width = 1 }), ui.text(lines, { width = size }), ui.text("", { width = 1 }), height = #lines }
              or ui.text("", { height = 0 }),
            ui.text(note .. "\nIt works once, for 10 minutes. A paired device can do what you can do here.", { wrap = true }),
          },
          title = { ui.span(" Pair a device ", "accent", true) }, style = "line",
          footer = { ui.span(" y copy link  Esc close ", "muted") },
        },
      }
    end,
  }
  ui.float(pairing)
end

function M.pair()
  M.start()
  if not process then return end
  -- The process reports its address once it can answer.
  for _ = 1, 100 do
    if address or not process then break end
    naive.sleep(100)
  end
  if not address then return end
  local base = shared()
  if not base then
    local choice = naive.ui.select({
      { label = "My Tailscale devices", detail = "Runs tailscale serve on port " .. M.port, tailscale = true },
      { label = "Only this computer", detail = address },
    }, {
      header = "Who can open the pages?", action = "continue",
      format_item = function(item) return item.label, item.detail end,
    })
    if not choice then return end
    base = address
    if choice.tailscale then
      local url, reason = M.share()
      if not url then return naive.notify("Tailscale · " .. (reason or "could not share"), { kind = "error" }) end
      base = url
    end
  end
  show(ask({ type = "pair", base = base }, "pairing"))
end

function M.devices()
  if not process then return naive.notify("Turn on the web first") end
  local list = ask({ type = "devices" }, "devices").devices
  local device = naive.ui.select(list, {
    header = "Paired devices", empty = "No paired devices", action = "unpair",
    format_item = function(item) return item.name, "paired " .. os.date("%Y-%m-%d %H:%M", item.paired) end,
  })
  if not device then return end
  ask({ type = "revoke", device = device.id }, "devices")
  naive.notify(device.name .. " can no longer connect")
end

function M.menu()
  local items = { { "Pair a device", "Scan a code or copy a link", M.pair } }
  if process then
    items[#items + 1] = { "Paired devices", "See or remove them", M.devices }
    items[#items + 1] = { "Stop sharing", "Remove the address from Tailscale", M.unshare }
    items[#items + 1] = { "Turn off", address or "Starting", M.stop }
  else
    items[#items + 1] = { "Turn on", "For devices that are already paired", M.start }
  end
  local choice = naive.ui.select(items, {
    header = "Web", action = "choose",
    format_item = function(item) return item[1], item[2] end,
  })
  if choice then choice[3]() end
end

ui.highlight.defaults { ["web.qr"] = { fg = "#000000", bg = "#ffffff" } }

---Turn the pages on every time Naive starts. Call it from init.lua.
---@param options? {port?: integer, turns?: integer, items?: integer, recent?: integer}
function M.setup(options)
  for key, value in pairs(options or {}) do M[key] = value end
  -- Configuration cannot launch programs, so wait until the workspace runs.
  naive.defer(0, M.start, true)
end

return M
