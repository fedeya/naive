local board = require("naive.message_board")
local ui = require("naive.ui")
local rows = require("naive.ui.rows")
local conversation = require("naive.conversation")
local M = {}
local windows = naive.windows
local empty = { channels = {}, threads = {}, names = {} }

local function snapshot()
  return board.mirror.get("board") or empty
end

local function change(view, action, args)
  args = args or {}
  args.action, args.root, args.room = action, view.root, args.room or view.room
  local result, reason = naive.bridge.call("message_board.change", args)
  if not result then
    naive.notify(reason, { kind = "error" })
  end
  return result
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

local function show(owner, room, id)
  if windows.session() ~= owner then
    return
  end
  local uri = "board://" .. room .. (id and "/" .. id or "")
  local resource = naive.resources.get_or_create { uri = uri }
  windows.open(resource, { reuse = true })
end

local function resource(uri)
  local name, number = uri:match("^board://([%w_-]+)/(%d+)$")
  name = name or uri:match("^board://([%w_-]+)$")
  local session = naive.sessions.list({ id = windows.session() })[1]
  if not name or not session or session.host then
    return
  end
  local owner = session.id
  local view = { root = session.root, room = name, thread = tonumber(number) }
  local function current_thread()
    local thread = board.find(snapshot(), view.thread)
    if thread and thread.channel == view.root and thread.room == name then
      return thread
    end
  end

  local function title()
    if not view.thread then
      return "#" .. name
    end
    local thread = current_thread()
    return "#" .. view.thread .. (thread and " " .. thread.title or "")
  end

  local function channel()
    return board.room(snapshot(), view.root, view.room)
  end

  local function write(_, ctx)
    if view.thread and not current_thread() then
      return
    end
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
    local id = change(view, "post", { thread = view.thread, text = task or text, task = task and true or nil })
    if id then
      if not view.thread then
        show(owner, view.room, id)
      else
        local thread = board.find(snapshot(), id)
        local win = windows.get(ctx.window.id)
        if thread and win and win.uri == uri then
          win.state.jump = { item = "message:" .. #thread.messages }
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
        if not name or not change(view, "channel", { room = name }) then
          return
        end
      end
      show(owner, name)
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
        change(view, "member", { uuid = session.uuid })
      end
    end)
  end

  local function task(action, row)
    local id = row and row.thread or view.thread
    if not id then
      return
    end
    if action == "open" then
      local thread = board.find(snapshot(), id)
      local session = thread and thread.agent and naive.sessions.list({ uuid = thread.agent })[1]
      if not session then
        return naive.notify("No assigned agent")
      end
      naive.sessions.focus(session.id)
    else
      change(view, action, { thread = id })
    end
  end

  local keys = {
    i = { write, desc = "Write a message" },
    q = {
      function(_, ctx)
        windows.close(ctx.window.id)
      end,
      desc = "Close this board view",
    },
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
        change(view, "auto")
      end,
      desc = "Toggle automatic tasks",
    },
    h = {
      function()
        show(owner, view.room)
      end,
      desc = "Back to channel",
    },
  }

  local threads, messages
  local function list(data, win)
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
            show(owner, view.room, thread.id)
          end,
        }
      end
    end
    if #items == 0 then
      items[1] = { id = "new", text = { ui.span("  No messages yet", "muted") }, on_activate = write }
    end
    return threads:document(items, { key = "threads", reader = win:key("threads"), cursorline = "sidebar.selected" })
  end

  local rendered
  local function prepare_messages(thread, width)
    local key = table.concat({ thread.id, #thread.messages, width }, ":")
    if rendered == key then
      return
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
    messages:replace(items)
    rendered = key
  end

  local function setup(handle)
    if view.thread then
      messages = naive.buffers.get_or_create(handle, "messages")
      for key, action in pairs(keys) do
        naive.keymap.set("n", key, function(ctx)
          action[1](nil, ctx)
        end, { buffer = messages, desc = action.desc })
      end
    else
      threads = rows.view(handle, "threads", keys)
      threads:map()
    end
  end

  local function render(win)
    local data = snapshot()
    local thread = current_thread()
    if view.thread and not thread then
      return ui.column {
        ui.text("  Thread unavailable", { height = 1 }),
        ui.document { key = "messages", buffer = messages },
      }
    end
    local width = win.width
    local meta = thread and badge(thread, data)
    local help = thread and "i reply   h back" or "i write   c channels"
    for _, hint in ipairs {
      "m members",
      thread
          and thread.kind == "task"
          and (thread.done and "x reopen" or thread.agent and "o agent   x done" or "a run   x done")
        or "t task",
      "q close",
    } do
      if #help + #hint + 5 <= width then
        help = help .. "   " .. hint
      end
    end
    local suffix = thread and "   /   Thread " .. thread.id or ""
    local space = width - (meta and naive.str.width(meta[1].text) + 3 or 0) - (channel().auto and 7 or 0)
    if #suffix + #name + 3 > space then
      suffix = thread and " · #" .. thread.id or ""
    end
    local heading = { ui.span("  #" .. naive.str.truncate(name, math.max(1, space - #suffix - 3)), "text", true) }
    heading[#heading + 1] = ui.span(suffix, "muted")
    if meta then
      heading[#heading + 1] = ui.span("   " .. meta[1].text, "info")
    end
    if channel().auto then
      heading[#heading + 1] = ui.span("   Auto", "accent")
    end
    local lines = { heading }
    if not thread and win.height >= 7 then
      local handles = {}
      for uuid in pairs(channel().members or {}) do
        handles[#handles + 1] = board.handle(data.names[uuid])
      end
      table.sort(handles)
      local label = #handles > 0 and table.concat(handles, "  ") or "m  Add members"
      local span = ui.span("  " .. naive.str.truncate(label, math.max(1, width - 3)), "muted")
      span.on_click = members
      lines[#lines + 1] = { span }
    end
    if win.height >= 8 then
      lines[#lines + 1] = {}
    end
    local reader = win:key(thread and "messages" or "threads")
    local body
    if thread then
      body = ui.document {
        key = "messages",
        buffer = messages,
        navigate = win.state.jump,
        prepare = function(widths)
          prepare_messages(thread, math.min(table.unpack(widths)))
        end,
      }
    else
      body = list(data, win)
    end
    return ui.column {
      ui.text(lines, { key = "heading", height = #lines, dim_with = reader }),
      body,
      win.height >= 6
          and ui.text({ { ui.span("  " .. help, "muted") } }, { key = "help", height = 1, dim_with = reader })
        or nil,
    }
  end

  return { title = title, setup = setup, render = render }
end

local function open(text)
  local session = naive.sessions.list({ active = true })[1]
  if not session or session.host then
    return naive.notify("Open a local session")
  end
  if not text or text == "" then
    local win = windows.current()
    if win and win.uri:match("^board://") then
      return naive.tabs.agent()
    end
    return show(session.id, "general")
  end
  local target, body = text:match("^#([%w_-]+)%s+(.+)")
  local name = target or "general"
  if name ~= "general" and not board.rooms(snapshot(), session.root)[name] then
    return naive.notify("Unknown channel #" .. name)
  end
  local id = change({ root = session.root, room = name }, "post", { text = body or text })
  if id then
    show(session.id, name, id)
  end
end

local function board_prompt(item, view)
  local job = item.data.origin.data
  local label = "Board #" .. job.thread
  local summary = { ui.span(label, "info") }
  if job.preview then
    local room = math.max(0, view.width - 2 * naive.transcript.gutter - #label - 6)
    summary[#summary + 1] = ui.span("  " .. naive.str.truncate(job.preview, room), "text")
  end
  return {
    ui.fold {
      key = "board",
      summary = summary,
      children = { ui.text(view.text(), { key = "prompt", guide = "muted" }) },
    },
  }
end

function M.setup()
  naive.transcript.origins["message_board.reply"] = board_prompt
  naive.resources.register("board", {
    open = resource,
    save = function()
      return true
    end,
    restore = function()
      return { split = "right" }
    end,
  })
  naive.display.register(function(request)
    if request.uri:match("^board://") and not request.split and not request.overlay then
      return { group = "context", direction = "right", min_width = 34 }
    end
  end, { desc = "Open board channels and threads beside the conversation" })
  naive.keymap.set("n", "<leader>b", function()
    open()
  end, { desc = "Message board" })
  naive.commands.add("board", open, { desc = "Open the board or send a message", args = "optional" })
end

return M
