local epic = require("naive.epic")
local agent_panels = require("naive.agent_panels")
local ui = require("naive.ui")
local requests = require("naive.epic.requests")
local compose = require("naive.epic.composer")
local conversation = require("naive.conversation")
local pull_url = require("naive.github.api").pull_url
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
---@return Naive.Span[]
local function row(task)
  local session = task.session
  local details, chosen = {}, epic.model(session)
  if task.state ~= "done" then
    details[1] = labels[task.state]
  end
  if chosen then
    details[#details + 1] = chosen.label or chosen.value
  end
  details[#details + 1] = conversation.agent(session.provider)
  local urgent = task.state == "waiting" or task.state == "failed"
  return {
    ui.span(epic.squash(conversation.title(session))),
    ui.span("  " .. epic.squash(table.concat(details, " · ")), urgent and "warning" or "muted"),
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
    parts[#parts + 1] = asked .. (asked == 1 and " decision" or " decisions")
  end
  return table.concat(parts, " · ")
end

local heading = { open = ui.span("  ▾ ", "muted"), closed = ui.span("  ▸ ", "muted") }
local bullet = {
  open = ui.span("    ▾ ", "muted"),
  closed = ui.span("    ▸ ", "muted"),
  leaf = ui.span("    • ", "muted"),
}

local function markdown(block, text)
  if block.lines then
    return block.lines
  end
  local lines = {}
  for i, spans in ipairs(ui.markdown(text, nil, { logical = true, actions = require("naive.links").actions("message", text) })) do
    lines[i] = {
      id = tostring(i),
      spans = spans,
      prefix = spans.prefix_spans,
      background = spans.background,
      padding = spans.background ~= nil,
      wrap_words = not spans.background,
      continuation = spans.continuation_span,
      fill = spans.rule and ui.span("─", "muted"),
    }
  end
  if #lines == 0 then
    lines[1] = { id = "1", text = "" }
  end
  block.lines = lines
  return lines
end

local function decision(lines, target)
  if target.blocks then
    lines[#lines + 1] = { id = "blocks", spans = { ui.span("Blocks  ", "muted"), ui.span(epic.squash(target.blocks)) } }
  end
  if target.options then
    local choices = {}
    for i, option in ipairs(target.options) do
      local recommended = option == target.recommendation
      choices[#choices + 1] =
        ui.span((i > 1 and "   " or "") .. i .. " " .. option, recommended and "accent" or "info", true)
      if recommended then
        choices[#choices + 1] = ui.span(" (recommended)", "accent")
      end
    end
    lines[#lines + 1] = { id = "options", spans = choices }
  elseif target.recommendation then
    lines[#lines + 1] = {
      id = "recommendation",
      spans = { ui.span("Recommended  ", "accent"), ui.span(epic.squash(target.recommendation)) },
    }
  end
end

local function blank(id, parent)
  return { id = id, parent = parent, lines = { { id = "space", text = "" } } }
end

---@param parts Epic.Section[]
---@param tasks Epic.Task[]
local function contents(parts, tasks, coordinator, pulls)
  local items, sessions, folds, seen = {}, {}, {}, {}
  local actions, owners = {}, {}
  for _, task in ipairs(tasks) do
    owners[task.session.uuid] = conversation.title(task.session)
  end
  local tracked = epic.progress(parts)
  local states = { ["x"] = icons.done, ["~"] = icons.working, ["!"] = icons.waiting, [" "] = icons.new }
  local function unique(key)
    seen[key] = (seen[key] or 0) + 1
    return seen[key] .. ":" .. key
  end
  local function section(id, label, count, style, folded)
    local previous = items[#items]
    if previous then
      items[#items + 1] = blank("space:" .. (previous.parent or "intro"), previous.parent)
    end
    folds[id] = true
    items[#items + 1] = {
      id = id,
      folded = folded,
      marker = heading,
      lines = {
        {
          id = "title",
          spans = {
            ui.span(label, style or "text", true),
            ui.span(count > 0 and "  " .. count or "", "muted"),
          },
        },
      },
    }
  end
  local function rows(list, parent)
    for _, task in ipairs(list) do
      local id = "task:" .. task.session.uuid
      sessions[id] = task.session.id
      local icon = icons[task.state]
      items[#items + 1] = {
        id = id,
        parent = parent,
        wrap_words = true,
        marker = { open = ui.span("    " .. icon.text .. " ", icon.style) },
        lines = { { id = "task", spans = row(task) } },
      }
    end
  end
  local function notes(part)
    local parent
    if part.name then
      parent = unique("section:" .. part.name)
      section(
        parent,
        part.name == epic.questions and "Needs your decision" or part.name,
        part.items,
        part.name == epic.questions and "warning" or part.name == epic.reviews and "info" or nil,
        epic.folded[part.name]
      )
    end
    for _, block in ipairs(part.blocks) do
      local state = part.name == "Plan" and block.item and epic.state(block.text)
      local text = state and block.text:sub(4):gsub("^%s+", "") or block.text
      local id = unique(naive.json.encode { parent or "", block.item, text })
      local lines = markdown(block, text)
      local marker = block.item and bullet or { open = ui.span("    ") }
      if state then
        local icon = states[state]
        local mark = ui.span("    " .. icon.text .. " ", icon.style)
        marker = { open = mark, closed = mark, leaf = mark }
      end
      local target
      if coordinator and block.item and epic.request(part.name) then
        target = requests.target(coordinator, part.name, block.text)
        actions[id] = target
        lines = { table.unpack(lines) }
        local owner = owners[target.uuid]
        if owner then
          local first = lines[1]
          local spans =
            { ui.span(naive.str.truncate(epic.squash(owner), 24) .. " · ", "info"), table.unpack(first.spans or {}) }
          lines[1] = { id = first.id, spans = spans, prefix = first.prefix, continuation = first.continuation }
        end
        decision(lines, target)
      end
      folds[id] = block.item
      items[#items + 1] = {
        id = id,
        parent = parent,
        lines = lines,
        wrap_words = true,
        folded = block.item and part.name ~= epic.questions,
        foldable = block.item,
        marker = marker,
        preview = block.item and ui.span("…", "muted") or nil,
      }
      if target and target.answer then
        local reply = "reply:" .. id
        actions[reply] = target
        items[#items + 1] = {
          id = reply,
          parent = parent,
          wrap_words = true,
          folded = true,
          preview = ui.span("…", "muted"),
          foldable = true,
          marker = { open = ui.span("      ↳ ", "accent") },
          lines = {
            { id = "answer", spans = { ui.span("You  ", "accent", true), ui.span(epic.squash(target.answer)) } },
          },
        }
        folds[reply] = true
      end
    end
  end
  local first = 1
  if parts[1] and not parts[1].name then
    notes(parts[1])
    first = 2
  end
  while parts[first] and (epic.request(parts[first].name) or parts[first].name == "Plan" and tracked) do
    notes(parts[first])
    first = first + 1
  end
  local urls = {}
  if #pulls > 0 then
    section("pulls", "Pull requests", #pulls)
    for _, pull in ipairs(pulls) do
      local key = "pull:" .. pull.url:lower()
      urls[key] = pull.url
      local repo = pull.url:match(pull_url)
      local owner = owners[pull.owner] or "Coordinator"
      local style = pull.conflicting and "warning"
        or pull.state == "merged" and "accent"
        or pull.state == "closed" and "muted"
        or "info"
      items[#items + 1] = {
        id = key,
        parent = "pulls",
        wrap_words = true,
        marker = { open = ui.span("    ↗ ", "muted") },
        lines = {
          {
            id = "pull",
            spans = {
              ui.span(pull.label, style, true),
              ui.span("  " .. repo .. " · " .. epic.squash(owner), "muted"),
            },
          },
        },
      }
    end
  end
  local open, finished = epic.split(tasks)
  if #open > 0 then
    section("tasks", "Tasks", #open)
    rows(open, "tasks")
  end
  if #finished > 0 then
    section("finished", table.concat(counts(finished, { "done", "stopped" }), " · "), 0, "muted", true)
    rows(finished, "finished")
  end
  for i = first, #parts do
    notes(parts[i])
  end
  return items, sessions, folds, actions, tracked, urls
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

---@param path? string
---@param host? string
local function edit(path, host)
  if path and (host or naive.host.remote) then
    return naive.notify("These notes are on " .. (host or "another computer") .. " · " .. path)
  end
  if path and not require("naive.editor").open(path, nil, false) then
    naive.notify("Set $EDITOR to edit " .. path)
  end
end

local resource = {
  open = function(uri)
    local id = uri:match("^epic://([%w-]+)$")
    if not id then
      return
    end
    local text, file, failed, host = "", nil, nil, nil
    local disposed = false
    local function read(done)
      bridge.call("epic.notes", id, function(latest, reason)
        if disposed then
          return
        end
        failed = reason
        if latest then
          file = latest.path
        end
        done(latest and latest.text)
      end, { host = host })
    end
    local delivery, tokens, pulls = "", "", {}
    local items, urls, editing, draft
    local tasks, visible, parts = {}, false, epic.outline(text)
    local buffer, targets, folds, summary, coordinator, actions, progress_line
    local function publish()
      items, targets, folds, actions, progress_line, urls = contents(parts, tasks, coordinator, pulls)
      buffer:replace(items)
      summary = progress(tasks, asked(parts))
    end
    ---@param latest? string
    local function refresh(latest)
      local previous, before, owner = text, tasks, coordinator
      coordinator = nil
      local previous_delivery, previous_tokens = delivery, tokens
      if latest and latest ~= text and utf8.len(latest) then
        text, parts = latest, epic.outline(latest)
      end
      local old_pulls = pulls
      tasks, delivery, tokens, pulls = {}, "", "", {}
      local sessions = naive.sessions.list()
      for _, session in ipairs(sessions) do
        if session.links[link] == id then
          coordinator, host = session, session.host
          tasks = epic.tasks(sessions, session.id)
          delivery, tokens, pulls = epic.metrics(session, tasks)
          break
        end
      end
      if previous_delivery ~= delivery or previous_tokens ~= tokens then
        ui.redraw()
      end
      if previous ~= text or #before ~= #tasks or #old_pulls ~= #pulls then
        return true
      end
      if (owner and owner.uuid) ~= (coordinator and coordinator.uuid) then
        return true
      end
      for i, pull in ipairs(pulls) do
        local old = old_pulls[i]
        if old.url ~= pull.url or old.label ~= pull.label or old.owner ~= pull.owner then
          return true
        end
      end
      for _, target in pairs(actions or {}) do
        if not coordinator or coordinator.links[target.key] ~= target.raw then
          return true
        end
      end
      local check_order = false
      for i, task in ipairs(tasks) do
        local old, new = before[i].session, task.session
        if not epic.unfinished(task) and old.updated_at ~= new.updated_at then
          check_order = true
        end
        if
          before[i].state ~= task.state
          or old.id ~= new.id
          or old.uuid ~= new.uuid
          or conversation.title(old) ~= conversation.title(new)
          or old.provider ~= new.provider
        then
          return true
        end
        local a, b = epic.model(old), epic.model(new)
        if (a and (a.label or a.value)) ~= (b and (b.label or b.value)) then
          return true
        end
      end
      if check_order then
        local _, old = epic.split(before)
        local _, new = epic.split(tasks)
        for i, task in ipairs(old) do
          if task.session.id ~= new[i].session.id then
            return true
          end
        end
      end
    end
    local function update(latest)
      if refresh(latest) and buffer then
        publish()
      end
    end
    local function poll()
      if not visible then
        return
      end
      read(function(latest)
        update(latest)
        if visible then
          naive.defer(epic.poll_ms, poll)
        end
      end)
    end
    local function stop()
      visible = false
      naive.cancel_timer(poll)
    end
    refresh()
    if not coordinator and not host then
      local current = naive.sessions.list({ id = naive.windows.session() })[1]
      host = current and current.host or nil
    end
    read(update)
    if failed then
      return
    end
    return {
      title = "Goal",
      setup = function(resource)
        buffer = naive.buffers.get_or_create(resource, "outline")
        draft = naive.buffers.get_or_create(resource, "reply")
        publish()
        naive.keymap.set("n", "<CR>", function(ctx)
          local key = ctx.target.item
          local session = targets[key]
          if actions[key] and actions[key].section == epic.reviews then
            requests.open(actions[key])
          elseif urls[key] then
            update()
            if not urls[key] then
              return ctx:no_target()
            end
            require("naive.links").open(urls[key])
          elseif session then
            update()
            if targets[key] ~= session then
              return ctx:no_target()
            end
            naive.sessions.focus(session)
          elseif folds[key] then
            ctx.reader:fold(key, not ctx.reader:folded(key))
          else
            return ctx:no_target()
          end
          return ctx:handled()
        end, { buffer = buffer, target = "item", desc = "Open task, evidence or PR, or toggle fold" })
        local function action(lhs, desc, run)
          naive.keymap.set("n", lhs, function(ctx)
            local target = actions[ctx.target.item]
            if not target then
              return ctx:no_target()
            end
            run(target, ctx)
            return ctx:handled()
          end, { buffer = buffer, target = "item", desc = desc })
        end
        action("r", "Reply to the requesting session", function(target, ctx)
          requests.reply(target, function(session, send)
            local projection = {}
            local source = ctx.target.item:gsub("^reply:", "")
            for _, item in ipairs(items) do
              projection[#projection + 1] = item
              if item.id == ctx.target.item then
                projection[#projection + 1] = blank("reply-space", item.parent)
                for i = 1, 3 do
                  projection[#projection + 1] = blank("gap:" .. i, item.parent)
                end
              end
            end
            draft:replace(projection)
            editing = {
              window = ctx.window.id,
              navigate = {
                from = buffer,
                item = "gap:3",
                folds = {
                  [source] = false,
                },
              },
            }
            compose(session, target, editing, send)
            editing = nil
          end)
        end)
        action("gd", "Go to the source of a question or review", requests.jump)
        naive.keymap.set("n", "gp", function(ctx)
          local heading = ctx.document:item_bounds("pulls")
          if not heading then
            return ctx:no_target()
          end
          ctx.reader:fold("pulls", false)
          ctx.reader:move(heading)
          return ctx:handled()
        end, { buffer = buffer, desc = "Jump to pull requests" })
        naive.keymap.set("n", "e", function()
          edit(file, host)
        end, { buffer = buffer, desc = "Edit notes" })
        naive.keymap.set("n", "q", function(ctx)
          naive.windows.close(ctx.window.id)
        end, { buffer = buffer, desc = "Close epic" })
        resource:on("visible", function()
          visible = true
          poll()
        end)
        resource:on("hidden", stop)
        resource:on("dispose", function()
          disposed = true
          stop()
        end)
      end,
      render = function(win)
        local reply = editing and editing.window == win.id and editing
        if reply then
          reply.key = win:key("epic")
        end
        local help = win.width < 45 and "  Enter open/fold · e edit · q close"
          or "  Enter open or fold · e edit notes · q close"
        if next(actions) then
          help = win.width < 45 and "  r reply · gd source · q close"
            or win.width < 60 and "  Enter open · r reply · gd source · q close"
            or "  Enter open/fold · r reply · gd source · e edit · q close"
        end
        if #pulls > 0 and win.width >= 52 then
          help = next(actions) and "  Enter open · r reply · gd source · gp PRs · q close"
            or "  Enter open/fold · gp PRs · e edit · q close"
        end
        local room = math.max(0, win.width - 4)
        local function detail(line)
          return { ui.span("  " .. naive.str.truncate(line, room), "muted") }
        end
        local heading = {
          { ui.span("  " .. naive.str.truncate(name(text), room), "info", true) },
          progress_line and { ui.span("  " .. naive.str.truncate(progress_line, room), "accent", true) }
            or detail("Tasks · " .. summary),
        }
        if delivery ~= "" and tokens ~= "" then
          local both = delivery .. " · " .. tokens
          if naive.str.width(both) <= room then
            heading[3] = detail(both)
          else
            heading[3], heading[4] = detail(delivery), detail(tokens)
          end
        elseif delivery ~= "" or tokens ~= "" then
          heading[3] = detail(delivery .. tokens)
        end
        heading[#heading + 1] = {}
        local reader = win:key("epic")
        return ui.column {
          ui.text(heading, { key = "heading", height = #heading, dim_with = reader }),
          ui.document {
            key = "epic",
            title = "Epic",
            on_link = require("naive.links").open,
            buffer = reply and draft or buffer,
            navigate = reply and reply.navigate,
            cursorline = true,
            activate_on_click = true,
          },
          ui.text({ { ui.span(naive.str.truncate(help, win.width), "muted") } }, { key = "help", height = 1, dim_with = reader }),
        }
      end,
    }
  end,
  save = function()
    return true
  end,
  restore = function()
    return { split = "right" }
  end,
}

---@return Naive.Session?
local function active()
  return naive.sessions.list({ active = true })[1]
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
    local created, reason = bridge.call(
      "epic.create",
      { session = session.uuid, title = text },
      nil,
      { host = session.host }
    )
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
      local owner, id = epic.find(sessions, session.id)
      if id then
        local notes, reason = bridge.call("epic.notes", id, nil, { host = owner.host })
        if not notes then
          return naive.notify(reason or "Notes not found")
        end
        local uri = "epic://" .. id
        local tree = naive.tabs.tree()
        if tree then
          for _, win in ipairs(naive.windows.list()) do
            if win.uri == uri and tree:get(win.group) then
              return naive.windows.focus(win.id)
            end
          end
        end
        return naive.windows.open(naive.resources.get_or_create { uri = uri }, { reuse = true })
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
    preset = "dropdown",
    prompt = "Epics",
    action = "open",
    format_item = function(session)
      return conversation.title(session),
        require("naive.projects").on(session.project, session.host) .. " · " .. progress(
          epic.tasks(sessions, session.id)
        )
    end,
  }, function(session)
    if session then
      naive.sessions.focus(session.id)
    end
  end)
end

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
  naive.display.register(function(req)
    if not req.split and not req.overlay and req.uri:match("^epic://") then
      return { group = "context", direction = "right", min_width = req.kind == "epic" and 32 or nil }
    end
  end, { context = true, desc = "Group epic notes with other context" })
  naive.resources.register("epic", resource)
  agent_panels.register("epic", { scheme = "epic" })
  naive.commands.add("epic", function(text)
    if not text or text == "" then
      local session = active()
      if session and epic.find(naive.sessions.list(), session.id) then return show() end
    end
    start(text and epic.squash(text) or "")
  end, { desc = "Turn this session into an epic", args = "optional" })
  naive.commands.add("epics", show, { desc = "Show the tasks and notes of an epic" })
  organize.decorators.epic = decorate
  epic.enabled.client = true
end

return M
