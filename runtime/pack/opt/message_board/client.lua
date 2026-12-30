local board = require("naive.message_board")
local ui = require("naive.ui")
local rows = require("naive.ui.rows")
local conversation = require("naive.conversation")
local M = {}
local view = {}
local empty = { channels = {}, threads = {}, names = {} }

local function snapshot()
  return board.mirror.get("board") or empty
end

local function channel()
  return board.room(snapshot(), view.root, view.room)
end

local function change(action, args)
  args = args or {}
  args.action, args.root, args.room = action, view.root, args.room or view.room
  local result, reason = naive.bridge.call("message_board.change", args)
  if not result then
    naive.notify(reason, { kind = "error" })
  end
  return result
end

local function show(name, id, row)
  view.room, view.thread = name, id
  naive.defer(0, function()
    if not view.open or view.room ~= name or view.thread ~= id then
      return
    end
    if id then
      ui.set_cursor("messages", "message:1")
    else
      local data = snapshot()
      for i = #data.threads, 1, -1 do
        local item = data.threads[i]
        if item.room == name and item.channel == view.root then
          row = row or item.id
          break
        end
      end
      ui.set_cursor("threads", row and tostring(row) or "new")
    end
  end)
end

local function write()
  local prompt = view.thread and "Reply to #" .. view.thread or "Message #" .. view.room
  local members = channel().members or {}
  local count = 0
  for _ in pairs(members) do
    count = count + 1
  end
  if count > 0 and not view.thread then
    prompt = prompt .. " · @mention or all " .. count
  end
  local text = ui.input(prompt)
  if not text or not text:find("%S") then
    return
  end
  local task = not view.thread and text:match("^/task%s+(.+)")
  local id = change("post", { thread = view.thread, text = task or text, task = task and true or nil })
  if id then
    if not view.thread then
      show(view.room, id)
    else
      local thread = board.find(snapshot(), id)
      if thread then
        ui.set_cursor("messages", "message:" .. #thread.messages)
      end
    end
  end
end

local function channels()
  local names = { "general" }
  for name in pairs(board.rooms(snapshot(), view.root)) do
    if name ~= "general" then
      names[#names + 1] = name
    end
  end
  table.sort(names)
  return names
end

local function choose()
  local items = channels()
  table.insert(items, 1, "+ New channel")
  ui.select(items, { preset = "dropdown", prompt = "Channels" }, function(name)
    if not name then
      return
    end
    if name == items[1] then
      name = ui.input("Channel name")
      if not name or not change("channel", { room = name }) then
        return
      end
    end
    show(name)
  end)
end

local function members()
  local items = {}
  local data = snapshot()
  local joined = channel().members or {}
  for _, session in ipairs(naive.sessions.list()) do
    if not session.host and session.root == view.root and (session.saved or joined[session.uuid]) then
      items[#items + 1] = session
    end
  end
  if #items == 0 then
    return naive.notify("Start a conversation before adding a member")
  end
  ui.select(items, {
    preset = "dropdown",
    prompt = "Members of #" .. view.room,
    action = "toggle",
    format_item = function(session)
      local name = data.names[session.uuid]
      return conversation.title(session),
        (joined[session.uuid] and "Remove " or "Add ") .. (name and board.handle(name) or conversation.agent(
          session.provider
        ))
    end,
  }, function(session)
    if session then
      change("member", { uuid = session.uuid })
    end
  end)
end

local function leave()
  view.open = false
  ui.redraw()
end

local function task(action, row)
  local id = row and row.thread or view.thread
  if not id then
    return
  end
  if action == "open" then
    local thread = board.find(snapshot(), id)
    local session = thread.agent and naive.sessions.list({ uuid = thread.agent })[1]
    if not session then
      return naive.notify("No assigned agent")
    end
    leave()
    naive.sessions.focus(session.id)
  else
    change(action, { thread = id })
  end
end

local keys = {
  i = { write, desc = "Write a message" },
  q = { leave, desc = "Leave board" },
  m = { members, desc = "Toggle channel members" },
  c = { choose, desc = "Choose or create a channel" },
  t = {
    function(row)
      task("task", row)
    end,
    desc = "Make a task",
  },
  a = {
    function(row)
      task("launch", row)
    end,
    desc = "Start task",
  },
  x = {
    function(row)
      task("done", row)
    end,
    desc = "Close or reopen task",
  },
  o = {
    function(row)
      task("open", row)
    end,
    desc = "Open agent",
  },
  A = {
    function()
      change("auto")
    end,
    desc = "Toggle automatic tasks",
  },
  h = {
    function()
      show(view.room, nil, view.thread)
    end,
    desc = "Back to channel",
  },
}

local threads, navigation, messages
local function sidebar(data)
  local list = {}
  for _, name in ipairs(channels()) do
    local active = name == view.room
    list[#list + 1] = {
      id = name,
      text = { ui.span("  #" .. name, active and "accent" or "text", active) },
      on_activate = function()
        show(name)
      end,
    }
  end
  local handles = {}
  for uuid in pairs(channel().members or {}) do
    handles[#handles + 1] = board.handle(data.names[uuid])
  end
  table.sort(handles)
  list[#list + 1] = { id = ":gap", text = { ui.span("") } }
  list[#list + 1] =
    { id = ":members", text = { ui.span("  Members  " .. #handles, "muted", true) }, on_activate = members }
  for _, handle in ipairs(handles) do
    list[#list + 1] = { id = handle, text = { ui.span("  " .. handle) }, on_activate = members }
  end
  return ui.column {
    width = 23,
    background = "panel",
    ui.text(
      { { ui.span("  " .. naive.str.truncate(view.root:match("[^/]+$") or view.root, 19), "text", true) }, "" },
      { height = 2 }
    ),
    navigation:document(list, { key = "channels", cursorline = "sidebar.selected" }),
  }
end

local function badge(thread, data)
  if thread.kind == "message" then
    return
  end
  if thread.done then
    return { ui.span("Done", "muted") }
  end
  return { ui.span(data.names[thread.agent] or "Task", "info") }
end

local function list(data)
  local items = {}
  for i = #data.threads, 1, -1 do
    local thread = data.threads[i]
    if thread.channel == view.root and thread.room == view.room then
      local count = 0
      for _, message in ipairs(thread.messages) do
        if not message.event then
          count = count + 1
        end
      end
      local author = thread.messages[1].by
      items[#items + 1] = {
        id = tostring(thread.id),
        thread = thread.id,
        copy = thread.title,
        prefix = { ui.span("  " .. author .. "  ", "muted") },
        text = { ui.span(thread.title, thread.done and "muted" or "text") },
        trail = count > 1 and { ui.span("  " .. (count - 1) .. (count == 2 and " reply" or " replies"), "accent") }
          or nil,
        right = badge(thread, data),
        on_activate = function()
          show(view.room, thread.id)
        end,
      }
    end
  end
  if #items == 0 then
    items[1] = { id = "new", text = { ui.span("  No messages yet", "muted") }, on_activate = write }
  end
  return threads:document(items, { key = "threads", cursorline = "sidebar.selected" })
end

local rendered
local function discussion(thread, width)
  local key = table.concat({ thread.id, #thread.messages, width }, ":")
  if rendered == key then
    return ui.document { key = "messages", buffer = messages }
  end
  local items = {}
  local function push(id, spans)
    items[#items + 1] = { id = id, wrap_words = true, lines = { { id = "line", spans = spans } } }
  end
  for i, message in ipairs(thread.messages) do
    local id = "message:" .. i
    if i > 1 then
      push("gap:" .. i, { ui.span("") })
    end
    if message.event then
      push(id, { ui.span("  " .. message.by .. " " .. message.text, "muted") })
    else
      push(id, {
        ui.span("  " .. message.by, message.agent and "info" or "accent", true),
        ui.span("  " .. os.date("%H:%M", message.at), "muted"),
      })
      for n, line in ipairs(ui.markdown(message.text, math.max(1, width - 4))) do
        table.insert(line, 1, ui.span("  "))
        push(id .. ":" .. n, line)
      end
    end
  end
  return ui.document {
    key = "messages",
    buffer = messages,
    prepare = function()
      messages:replace(items)
      rendered = key
    end,
  }
end

local function render(ctx)
  local data = snapshot()
  local side = ctx.width >= 76 and sidebar(data)
  local width = ctx.width - (side and 23 or 0)
  local thread = board.find(data, view.thread)
  local title = "  #" .. view.room
  local meta = thread and badge(thread, data)
  local help = thread and "i reply   h back   m members" or "i write   c channels   m members"
  local extra = "   t task"
  if thread and thread.kind == "task" then
    extra = thread.done and "   x reopen" or (thread.agent and "   o agent" or "   a run") .. "   x done"
  end
  if #help + #extra + 2 <= width then
    help = help .. extra
  end
  if #help + 11 <= width then
    help = help .. "   q exit"
  end
  local heading = { ui.span(title, "text", true) }
  if thread then
    heading[#heading + 1] = ui.span("   /   Thread " .. thread.id, "muted")
  end
  if meta then
    heading[#heading + 1] = ui.span("   " .. meta[1].text, "info")
  end
  if channel().auto then
    heading[#heading + 1] = ui.span("   Auto", "accent")
  end
  local main = ui.column {
    ui.text({ heading, "" }, { height = 2 }),
    thread and discussion(thread, width) or list(data),
    ui.text({ { ui.span("  " .. help, "muted") } }, { height = 1 }),
  }
  return ui.column { ui.text({ "" }, { height = 1 }), side and ui.row { side, main } or main }
end

local function open(text)
  if not text and view.open then
    return leave()
  end
  local session = naive.sessions.list({ active = true })[1]
  if not session or session.host then
    return naive.notify("Open a local session")
  end
  if view.root ~= session.root then
    view = { root = session.root, room = "general" }
  end
  local name, id = view.room, view.thread
  if text then
    local target, body = text:match("^#([%w_-]+)%s+(.+)")
    name = target or "general"
    if name ~= "general" and not board.rooms(snapshot(), view.root)[name] then
      return naive.notify("Unknown channel #" .. name)
    end
    id = change("post", { room = name, text = body or text })
    if not id then
      return
    end
  end
  view.open = true
  view.session = session.id
  show(name, id)
end

function M.setup()
  local resource = naive.resources.create {
    title = "Board",
    render = function(win)
      return ui.document { key = "body", buffer = win.primary }
    end,
  }
  threads = rows.view(resource, "board-threads", keys)
  navigation = rows.view(resource, "board-channels", keys)
  threads:map()
  navigation:map()
  messages = naive.buffers.get_or_create(resource, "board-messages")
  for key, action in pairs(keys) do
    naive.keymap.set("n", key, function()
      action[1]()
    end, { buffer = messages, desc = action.desc })
  end
  local workspace = ui.root()
  ui.root(function(ctx)
    return view.open and render(ctx) or workspace(ctx)
  end)
  naive.scope("message_board", { clear = true }):watch(naive.workspace.active_session, function()
    local active = naive.sessions.list({ active = true })[1]
    if view.open and (not active or active.id ~= view.session) then
      leave()
    end
  end)
  naive.keymap.set("n", "<leader>b", function()
    open()
  end, { desc = "Message board" })
  naive.commands.add("board", open, { desc = "Open the board or send a message", args = "optional" })
end

return M
