-- Commands, the view of the tasks and notes, and the marks in the sidebar.
local epic = require("naive.epic")
local ui = require("naive.ui")
local conversation = require("naive.conversation")
local github = require("naive.github")
local organize = require("naive.sessions")
local bridge = naive.bridge
local link = epic.links.notes

---@param text string
---@return string
local function name(text)
  return text:match("^# ([^\r\n]+)") or "Epic"
end

local icons = {
  waiting = ui.span("!", "warning"),
  failed = ui.span("!", "warning"),
  review = ui.span("◇", "info"),
  working = ui.span("●", "info"),
  new = ui.span("·", "muted"),
  done = ui.span("✓", "accent"),
  stopped = ui.span("■", "muted"),
}
local labels = {
  waiting = "needs you",
  failed = "failed",
  review = "in review",
  working = "working",
  new = "new",
  done = "done",
  stopped = "stopped",
}

---@param task Epic.Task
---@param width integer
---@return Naive.Span[]
local function row(task, width)
  local session = task.session
  local details, pulls, chosen = {}, github.label(session), epic.model(session)
  -- The pull request already says that it is open.
  if task.state ~= "done" and task.state ~= "review" then
    details[1] = labels[task.state]
  end
  if pulls ~= "" then
    details[#details + 1] = pulls
  end
  -- A narrow split cuts the end first.
  if chosen then
    details[#details + 1] = chosen.label or chosen.value
  end
  details[#details + 1] = conversation.agent(session.provider)
  local room = width - 7
  -- Keep the state on a narrow split. The title can take the rest.
  local detail = naive.str.truncate(table.concat(details, " · "), math.max(0, room * 3 // 5))
  local title =
    naive.str.truncate(epic.squash(conversation.title(session)), math.max(0, room - naive.str.width(detail) - 1))
  local gap = room - naive.str.width(title) - naive.str.width(detail)
  local urgent = task.state == "waiting" or task.state == "failed"
  return {
    ui.span("    "),
    icons[task.state],
    ui.span(" " .. title),
    ui.span((" "):rep(math.max(1, gap))),
    ui.span(detail, urgent and "warning" or "muted"),
  }
end

---@param tasks Epic.Task[]
---@param order string[]
---@return string[]
local function counts(tasks, order)
  local count, parts = {}, {}
  for _, task in ipairs(tasks) do
    count[task.state] = (count[task.state] or 0) + 1
  end
  for _, state in ipairs(order) do
    if count[state] then
      parts[#parts + 1] = count[state]
        .. " "
        .. (state == "waiting" and count[state] > 1 and "need you" or labels[state])
    end
  end
  return parts
end

---@param tasks Epic.Task[]
---@param asked? integer Open questions.
---@return string
local function progress(tasks, asked)
  local parts = counts(tasks, { "waiting", "failed", "review", "working" })
  table.insert(parts, 1, #tasks == 0 and "No tasks yet" or ("%d of %d done"):format(epic.done(tasks), #tasks))
  if asked and asked > 0 then
    parts[#parts + 1] = asked .. (asked == 1 and " question" or " questions")
  end
  return table.concat(parts, " · ")
end

---@param buf Naive.Buffer
---@param id string
---@param label string
---@param count integer
---@param style? string
---@param children fun(buf: Naive.Buffer)
local function section(buf, id, label, count, style, children)
  if #buf > 0 then
    buf:line("")
  end
  buf:fold(id, {
    ui.span(buf:open(id) and "  ▾ " or "  ▸ ", "muted"),
    ui.span(label, style or "text", true),
    ui.span(count > 0 and "  " .. count or "", "muted"),
  }, children)
end

-- One row per item. Those that need more unfold.
---@param buf Naive.Buffer
---@param id string
---@param lines Naive.Span[][]
local function item(buf, id, lines)
  local first = { table.unpack(lines[1] or {}) }
  if #lines <= 1 then
    table.insert(first, 1, ui.span("    • ", "muted"))
    return buf:line(first, { id = id })
  end
  local open = buf:open(id)
  table.insert(first, 1, ui.span(open and "    ▾ " or "    ▸ ", "muted"))
  -- A wrapped line keeps the space where it broke.
  if not open then
    first[#first + 1] = ui.span(first[#first].text:find(" $") and "…" or " …", "muted")
  end
  buf:fold(id, first, function()
    for i = 2, #lines do
      buf:line({ ui.span("      "), table.unpack(lines[i]) }, { id = id .. ":" .. (i - 1), toggle = id })
    end
  end)
end

---@param buf Naive.Buffer
---@param parts Epic.Section[]
---@param tasks Epic.Task[]
---@param width integer
local function contents(buf, parts, tasks, width, markdown)
  local function rows(list)
    for _, task in ipairs(list) do
      buf:line(row(task, width), { id = "task:" .. task.session.uuid, session = task.session.id })
    end
  end
  local function notes(part)
    local seen = {}
    for _, block in ipairs(part.blocks) do
      if block.item then
        -- Follow the text, so a fold stays put when other items change.
        local id = ("item:%s:%s"):format(part.name or "", block.text)
        seen[id] = (seen[id] or 0) + 1
        item(buf, seen[id] > 1 and id .. ":" .. seen[id] or id, markdown(block, 10))
      else
        for _, line in ipairs(markdown(block, 6)) do
          buf:line { ui.span("    "), table.unpack(line) }
        end
      end
    end
  end
  local first = 1
  if parts[1] and not parts[1].name then
    notes(parts[1])
    first = 2
  end
  -- What waits for the user goes above the tasks.
  if parts[first] and parts[first].name == epic.questions then
    local part = parts[first]
    section(buf, "section:" .. epic.questions, epic.questions, part.items, "warning", function()
      notes(part)
    end)
    first = first + 1
  end
  local open, finished = epic.split(tasks)
  if #open > 0 then
    section(buf, "tasks", "Tasks", #open, nil, function()
      rows(open)
    end)
  end
  if #finished > 0 then
    local label = table.concat(counts(finished, { "done", "stopped" }), " · ")
    if #open > 0 then
      buf:fold("finished", {
        ui.span(buf:open("finished") and "  ▾ " or "  ▸ ", "muted"),
        ui.span(label, "muted"),
      }, function()
        rows(finished)
      end)
    else
      section(buf, "finished", label, 0, "muted", function()
        rows(finished)
      end)
    end
  end
  for i = first, #parts do
    section(buf, "section:" .. parts[i].name, parts[i].name, parts[i].items, nil, function()
      notes(parts[i])
    end)
  end
end

---@param parts Epic.Section[]
---@return integer
local function asked(parts)
  for _, part in ipairs(parts) do
    if part.name == epic.questions then
      return part.items
    end
  end
  return 0
end

local function edit(path)
  if path and not require("naive.editor").open(path) then
    naive.notify("Set $EDITOR to edit " .. path)
  end
end

local resource = {
  open = function(uri)
    local id = uri:match("^epic://([%w-]+)$")
    if not id then
      return
    end
    -- The notes come from the daemon, so a view can open before they arrive.
    local text, file, failed = "", nil, nil
    local function read(done)
      bridge.call("epic.notes", id, function(latest, reason)
        failed = reason
        if latest then
          file = latest.path
        end
        done(latest and latest.text)
      end)
    end
    -- Rendering cannot list sessions or read files, so keep a copy.
    local tasks, visible, expanded = {}, false, {}
    local delivery, tokens = "", ""
    -- A task update can redraw the panel without changing any of its notes.
    -- Keep one width per resource. Folds decorate copies of the cached lines.
    local parts, lines, width = epic.outline(text), {}
    local function markdown(block, indent)
      if not lines[block] then
        lines[block] = ui.markdown(block.text, math.max(1, width - indent))
      end
      return lines[block]
    end
    ---@param latest? string
    local function refresh(latest)
      local previous, before = text, tasks
      local previous_delivery, previous_tokens = delivery, tokens
      if latest and latest ~= text then
        text, parts, lines = latest, epic.outline(latest), {}
      end
      tasks, delivery, tokens = {}, "", ""
      local sessions = naive.sessions.list()
      for _, session in ipairs(sessions) do
        if session.links[link] == id then
          tasks = epic.tasks(sessions, session.id)
          delivery, tokens = epic.metrics(session, tasks)
          break
        end
      end
      if previous_delivery ~= delivery or previous_tokens ~= tokens then
        return true
      end
      if previous ~= text or #before ~= #tasks then
        return true
      end
      for i, task in ipairs(tasks) do
        local old, new = before[i].session, task.session
        if
          before[i].state ~= task.state
          or old.id ~= new.id
          or old.updated_at ~= new.updated_at
          or old.title ~= new.title
          or old.provider ~= new.provider
          or github.label(old) ~= github.label(new)
        then
          return true
        end
        local a, b = epic.model(old), epic.model(new)
        if (a and (a.label or a.value)) ~= (b and (b.label or b.value)) then
          return true
        end
      end
    end
    ---@param latest? string
    local function update(latest)
      if refresh(latest) then
        ui.redraw()
      end
    end
    local function poll()
      if not visible then
        return
      end
      read(function(latest)
        update(latest)
        naive.defer(epic.poll_ms, poll)
      end)
    end
    -- Show the tasks until the notes arrive.
    refresh()
    read(update)
    if failed then
      return
    end
    return {
      title = "Epic",
      setup = function(resource)
        resource:on("visible", function()
          visible = true
          poll()
        end)
        resource:on("hidden", function()
          visible = false
        end)
        resource:on("dispose", function()
          visible = false
        end)
      end,
      render = function(win)
        local buf = ui.buffer {
          expanded = expanded,
          default_open = function(key)
            local title = key:match("^section:(.*)$")
            return key == "tasks" or title ~= nil and not epic.folded[title]
          end,
        }
        if width ~= win.width then
          width, lines = win.width, {}
        end
        contents(buf, parts, tasks, win.width, markdown)
        buf:map("e", function()
          edit(file)
        end)
        buf:map("q", function()
          naive.windows.close(win.id)
        end)
        local room = math.max(0, win.width - 4)
        local function detail(line)
          return { ui.span("  " .. naive.str.truncate(line, room), "muted") }
        end
        local heading = {
          { ui.span("  " .. naive.str.truncate(name(text), room), "info", true) },
          detail(progress(tasks, asked(parts))),
        }
        if delivery ~= "" and tokens ~= "" then
          local both = delivery .. " · " .. tokens
          if naive.str.width(both) <= room then
            heading[3] = detail(both)
          else
            heading[3], heading[4] = detail(delivery), detail(tokens)
          end
        else
          heading[3] = detail(delivery .. tokens)
        end
        return ui.column {
          ui.text(heading, { key = "heading", height = #heading }),
          buf:view {
            key = "epic",
            title = "Epic",
            on_activate = function(item)
              if item.session then
                return naive.sessions.focus(item.session)
              end
              local fold = item.fold or item.toggle
              if fold then
                return buf:toggle(fold)
              end
            end,
          },
          ui.text(
            { { ui.span("  Enter open or fold · e edit notes · q close", "muted") } },
            { key = "help", height = 1 }
          ),
        }
      end,
    }
  end,
  save = function()
    return true
  end,
  restore = function()
    return { split = "right", collapse_below = 100 }
  end,
}

-- Commands ---------------------------------------------------------------

---@return Naive.Session?
local function active()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then
      return session
    end
  end
end

---@param text string
local function start(text)
  local session = active()
  if not session then
    return naive.notify("Open a session in the project first")
  end
  if epic.find(naive.sessions.list(), session.id) then
    return naive.notify("This session already belongs to an epic · :epics")
  end
  -- The composer has not cleared a /epic prompt yet.
  local draft = naive.sessions.draft(session.id)
  local empty = not draft:find("%S") or draft:find("^/epic%s") or draft == "/epic"
  local id = session.id

  if not session.saved and not session.busy and not session.queued then
    if text == "" then
      return naive.notify("Usage: :epic <what you want done>")
    end
    if not empty then
      return naive.notify("Send or clear the draft first")
    end
    local created, reason = bridge.call("epic.create", { session = session.uuid, title = text })
    if not created then
      return naive.notify("Could not save the epic · " .. tostring(reason))
    end
    return naive.defer(0, function()
      naive.sessions.set_draft(id, text)
      naive.defer(0, function()
        naive.sessions.submit(id)
      end)
    end)
  end

  -- The agent knows the conversation, so let it write the notes.
  if naive.g.mcp == false then
    return naive.notify("Epics need the Naive tools · naive.g.mcp")
  end
  local prompt = "Turn this work into an epic" .. (text ~= "" and ": " .. text or ".")
  if session.busy then
    if not session.steerable then
      return naive.notify("Wait for the current turn to finish")
    end
    return naive.sessions.steer(id, prompt)
  end
  if session.queued then
    return naive.notify("Wait for the first prompt to start")
  end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then
    naive.sessions.load(id)
  end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then
    return naive.notify("Could not load this conversation")
  end
  naive.defer(0, function()
    naive.sessions.follow_up(id, prompt)
  end)
end

local function show()
  local sessions, epics = naive.sessions.list(), {}
  for _, session in ipairs(sessions) do
    if session.active then
      local _, id = epic.find(sessions, session.id)
      if id then
        local notes, reason = bridge.call("epic.notes", id)
        if not notes then
          return naive.notify(reason or "Notes not found")
        end
        return naive.windows.open(
          naive.resources.get_or_create { uri = "epic://" .. id },
          { split = "right", reuse = true, collapse_below = 100 }
        )
      end
    end
    if session.links[link] then
      epics[#epics + 1] = session
    end
  end
  if #epics == 0 then
    return naive.notify("No epics yet · :epic <what you want done>")
  end
  naive.ui.select(epics, {
    prompt = "Epics",
    action = "open",
    format_item = function(session)
      return conversation.title(session), session.project .. " · " .. progress(epic.tasks(sessions, session.id))
    end,
  }, function(session)
    if session then
      naive.sessions.focus(session.id)
    end
  end)
end

-- Mark the coordinator in the sidebar. Finished tasks leave that list, so the
-- count is the only trace of them there. The rows below show what needs you.
---@param session Naive.Session
---@param sessions Naive.Session[]
local function decorate(session, sessions)
  if not session.links[link] then
    return
  end
  local tasks = epic.tasks(sessions, session.id)
  return { mark = ui.span("◆", "info"), detail = #tasks > 0 and ("%d/%d"):format(epic.done(tasks), #tasks) or nil }
end

local M = {}

---@param opts? table
function M.setup(opts)
  epic.configure(opts)
  if epic.enabled.client then
    return
  end
  naive.resources.register("epic", resource)
  naive.commands.add("epic", function(text)
    start(text and epic.squash(text) or "")
  end, { desc = "Turn this session into an epic", args = "optional" })
  naive.commands.add("epics", show, { desc = "Show the tasks and notes of an epic" })
  organize.decorators.epic = decorate
  epic.enabled.client = true
end

return M
