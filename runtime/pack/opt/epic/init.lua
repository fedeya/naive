-- Coordinate tasks and share notes
-- Enable with :plugins or naive.pack.add("naive.epic") in init.lua.
-- "Turn this into an epic"      the agent starts one from the current session.
-- :epic Move login to the API   does the same from a command, or from scratch.
-- :epics                        shows the tasks and notes, or lists every epic.
--
-- An epic is work that takes several tasks and days. It is a link on its
-- coordinator, so it survives a restart. Every session delegated below the
-- coordinator belongs to it. The notes are a Markdown file that you and the
-- agents can edit.
local ui = require("naive.ui")
local conversation = require("naive.conversation")
local github = require("naive.github")
local organize = require("naive.sessions")

local M = {
  directory = naive.paths.data() .. "/epics",
  sections = { "Plan", "Decisions", "Open questions" },
  order = { "Open questions", "Plan" }, -- First in the view. The others keep the order of the file.
  folded = { Decisions = true }, -- Sections that start folded.
  item_chars = 240, -- Longest item that an agent can write.
  preferences = nil, ---@type string? How you want tasks delegated, such as the agent and model for each kind of work.
  context_bytes = 16000, -- Notes sent to each new task.
  poll_ms = 1000, -- How often a visible epic checks its tasks and file.
}

local link = "epic:notes"
-- Which notes a session knows. The prefix keeps it out of the links that agents list.
local known_link = "naive:epic:known"
local questions = "Open questions"
local tokens_link = "naive:epic:tokens"
local started_link = "naive:epic:started"
local first_link = "naive:epic:first_pr"

-- Delegated work, unlike a side chat or a subagent of the provider.
---@param session Naive.Session
---@return boolean
local function delegated(session) return session.links["naive:subagent"] == "spawn" end

M.coordinator = [[
This session coordinates an epic, which is work that can take days. Its notes outlive this conversation.
- Delegate one independent deliverable per owner with delegate_task. Give it acceptance criteria and the authorized scope. Keep implementation, tests, fixes, publication and CI together. Use isolation="worktree" for overlapping edits.
- Use send_message with the owner's session_id for follow-ups. If PR ownership is unclear, look up its URL with search_sessions before assigning it. A new session costs quota and loses context.
- Act on results, blockers and newly unblocked dependencies. Note changes and task results arrive automatically. Read the epic only for missing context. End your turn while owners work.
- Check results against acceptance criteria. Reuse evidence for unchanged code and inputs. Ask before merging.

Keep the notes current with update_epic. The user reads them at a glance, so write one sentence per item.
- Plan: the work that is left, one outcome per item. Remove an item once it is done.
- Decisions: what was settled and why. Replace a decision that changed.
- Open questions: only what the user has to decide. Ask one question per item and include your recommendation. Remove it once answered.
- Results, reviews, progress, commits and test counts are not notes. They stay in the task, which read_session returns, or in its pull request.

An open question does not replace work. If you can find the answer or choose a sensible default, do it and note the decision. Work that is left goes in the plan. Ask the user in the conversation too, and continue with everything that does not depend on the answer.]]

---How to staff tasks. Without this, agents give every task to their own model.
---Models choose badly between models that they know only by name, so point them
---to the user's preferences or to the defaults instead of asking for a guess.
---@return string
function M.staffing()
  local agents = naive.backends.list()
  table.sort(agents)
  local text = ([[
You are not limited to your own agent and model for tasks. This workspace has %s, and list_agents returns their models and defaults. Without a choice, a task runs on your model.
- What you know about these models can be out of date, so do not rank them by name. Unless the user's preferences say otherwise, use the default model of an agent, and ask before you choose a weaker one.
- Request an independent review for a concrete risk such as data loss or a breaking API change, or when required. Send findings back to the owner.
- When you propose tasks, name the agent and model of each one.]]):format(table.concat(agents, ", "))
  return M.preferences and text .. "\n\nThe user's preferences, which come first:\n" .. M.preferences or text
end

M.offer = [[
Call start_epic only when the user asks for an epic or accepts your suggestion. Suggest one when the work has grown into several tasks that will take days.]]

M.task = [[
Own this epic deliverable through verification and any authorized publication and CI fixes. Stay within the prompt. Reuse valid checks and rerun those affected by changes. Record only decisions affecting other tasks with update_epic. Escalate blockers promptly. Give one concise result with evidence, PR and remaining risks. Naive sends note changes automatically.]]

-- Added when the workspace has watch_pull_request.
M.watch = {
  coordinator = "A task that opens a pull request watches it and fixes its checks. You hear when they pass or when the task is stuck.",
  task = "If you open a pull request, call watch_pull_request, so that you fix its checks yourself.",
}

---@param text string
---@param role "coordinator"|"task"
---@param cwd string
---@return string
local function guide(text, role, cwd)
  for _, tool in ipairs(naive.tools.list(cwd)) do
    if tool.name == "watch_pull_request" then return text .. "\n\n" .. M.watch[role] end
  end
  return text
end

-- Notes ------------------------------------------------------------------

---@param id string
---@return string
function M.path(id)
  -- The ID can come from an epic:// URI.
  assert(id:match("^[%w-]+$"), "Invalid epic")
  return M.directory .. "/" .. id .. ".md"
end

---@param id string
---@return string?
local function read(id)
  return (naive.fs.read(M.path(id)))
end

---@param id string
---@param text string
---@return boolean? written
---@return string? reason
local function write(id, text)
  local made, reason = naive.fs.mkdir(M.directory, { mode = "700" })
  if not made then return nil, reason end
  return naive.fs.write(M.path(id), text)
end

local function squash(text) return (text:gsub("%s+", " "):gsub("^ ", ""):gsub(" $", "")) end

---@param text string
---@return string[]
local function split(text)
  local lines = {}
  for line in (text:gsub("\n*$", "\n")):gmatch("(.-)\r?\n") do lines[#lines + 1] = line end
  return lines
end

---Add and remove items in one section. Everything else stays as it is.
---@param text string
---@param section string
---@param add? string
---@param remove? string Text of an item, without its bullet.
---@return string
function M.edit(text, section, add, remove)
  local lines, first, last = split(text), nil, nil
  for i, line in ipairs(lines) do
    if first and line:find("^##? ") then break end
    if line:match("^## (.-)%s*$") == section then first = i end
    if first and line:find("%S") then last = i end
  end
  if not first then
    table.move({ "", "## " .. section }, 1, 2, #lines + 1, lines)
    first, last = #lines, #lines
  end
  if remove then
    local found
    for i = first + 1, last do
      local item = lines[i]:match("^%s*[-*] (.*)$")
      if item and squash(item) == squash(remove) then found = i break end
    end
    assert(found, "No such item in " .. section .. ". Call read_epic with full=true for its exact text.")
    table.remove(lines, found)
    if add then table.insert(lines, found, "- " .. squash(add)) end
  elseif add then
    -- Leave one blank line after the heading.
    if last == first then
      table.insert(lines, first + 1, "")
      last = first + 1
    end
    table.insert(lines, last + 1, "- " .. squash(add))
    if lines[last + 2] and lines[last + 2]:find("%S") then table.insert(lines, last + 2, "") end
  end
  return table.concat(lines, "\n") .. "\n"
end

---@class Epic.Section
---@field name? string Nil for the text above the first section.
---@field blocks {item: boolean, text: string}[] List items without their bullet, and the text between them.
---@field items integer

---Split notes for the view. The user can write any Markdown in them.
---@param text string
---@return Epic.Section[] sections Those with content, in the order of the view.
function M.outline(text)
  local list, section, block, fence = {}, nil, nil, false
  local function open(name)
    section, block = { name = name, blocks = {}, items = 0, at = #list + 1 }, nil
    list[#list + 1] = section
  end
  open()
  for i, line in ipairs(split(text)) do
    local item = not fence and line:match("^[-*] +(.*)$")
    if not fence and line:find("^## ") then
      open(squash(line:sub(4)))
    elseif item then
      block = { item = true, text = item }
      section.items = section.items + 1
      table.insert(section.blocks, block)
    elseif not (i == 1 and line:find("^# ")) then
      -- What is indented below an item belongs to it.
      if not fence and line:find("^%S") and block and block.item and block.gap then block = nil end
      if block then
        block.text = block.text .. "\n" .. (block.item and line:gsub("^  ", "", 1) or line)
        block.gap = not line:find("%S")
      elseif line:find("%S") then
        block = { item = false, text = line }
        table.insert(section.blocks, block)
      end
      if line:find("^%s*```") then fence = not fence end
    end
  end
  local rank, kept = {}, {}
  for i, name in ipairs(M.order) do rank[name] = i - #M.order end
  for _, entry in ipairs(list) do
    for _, part in ipairs(entry.blocks) do part.text = part.text:gsub("%s+$", "") end
    if #entry.blocks > 0 then kept[#kept + 1] = entry end
  end
  local function place(entry) return not entry.name and -math.huge or rank[entry.name] or entry.at end
  table.sort(kept, function(a, b) return place(a) < place(b) end)
  return kept
end

-- What each session knows --------------------------------------------------

-- A short name for a text, to tell which notes are new.
---@param text string
---@return string
local function fingerprint(text)
  local hash = 5381
  for i = 1, #text do hash = (hash * 33 + text:byte(i)) & 0xffffffff end
  return ("%08x"):format(hash)
end

---@param notes string
---@param only? string Section.
---@return {id: string, section: string, text: string}[]
local function pieces(notes, only)
  local list = {}
  for _, part in ipairs(M.outline(notes)) do
    for _, block in ipairs((not only or part.name == only) and part.blocks or {}) do
      local section = part.name or "Notes"
      list[#list + 1] = { id = fingerprint(section .. "\n" .. block.text), section = section, text = block.text }
    end
  end
  return list
end

---What changed in the notes since a session last knew them.
---@param known string "seen:" and the fingerprints, each one followed by a comma.
---@param notes string
---@param only? string Section. Nothing counts as removed then.
---@return string? changes Nil when nothing did.
---@return string known
function M.changes(known, notes, only)
  local lines, kept, count = {}, only and known or "seen:", 0
  for _, piece in ipairs(pieces(notes, only)) do
    local old = known:find(piece.id, 1, true)
    if not old then lines[#lines + 1] = ("- %s: %s"):format(piece.section, squash(piece.text)) end
    if not only or not old then kept = kept .. piece.id .. "," end
    if old then count = count + 1 end
  end
  local removed = only and 0 or select(2, known:gsub(",", "")) - count
  if removed > 0 then
    lines[#lines + 1] = ("- %d earlier %s changed or removed. Call read_epic with full=true if you relied on the old notes."):format(
      removed, removed == 1 and "note was" or "notes were")
  end
  return #lines > 0 and table.concat(lines, "\n") or nil, kept
end

-- A session knows what it writes itself.
---@param known? string
---@param before string
---@param after string
---@return string
local function learned(known, before, after)
  if not known then return (select(2, M.changes("", after))) end
  local old, new = {}, {}
  for _, piece in ipairs(pieces(before)) do old[piece.id] = true end
  for _, piece in ipairs(pieces(after)) do new[piece.id] = true end
  -- `seen:` has no comma after it, so the pattern skips it.
  known = known:gsub("(%x+),", function(id) return old[id] and not new[id] and "" or nil end)
  for id in pairs(new) do
    if not old[id] then known = known .. id .. "," end
  end
  return known
end

-- Sessions ---------------------------------------------------------------

---The coordinator of a session, which can be the session itself.
---@param sessions Naive.Session[]
---@param id Naive.SessionId
---@return Naive.Session? coordinator
---@return string? epic
function M.find(sessions, id)
  local by_id = {}
  for _, session in ipairs(sessions) do by_id[session.id] = session end
  local session = by_id[id]
  while session do
    if session.links[link] then return session, session.links[link] end
    if not delegated(session) then return end
    session = by_id[session.parent]
  end
end

---@class Epic.Task
---@field session Naive.Session
---@field state "waiting"|"failed"|"review"|"working"|"new"|"done"|"stopped"

local states = {
  needs_input = "waiting", error = "failed", interrupted = "stopped", done = "done", saved = "done",
  preparing = "working", sending = "working", working = "working", loading = "working",
}

-- A turn that ended with an open pull request still needs a review and a merge.
---@param session Naive.Session
---@return string
local function status(session)
  local state = session.queued and "working" or states[session.status] or "new"
  if state ~= "done" or session.stage == "settled" then return state end
  for _, pull in ipairs(github.pull_requests(session)) do
    if pull.state == "open" or pull.state == "linked" then return "review" end
  end
  return state
end

---Delegated sessions below a coordinator, each one after its parent.
---@param sessions Naive.Session[]
---@param root Naive.SessionId
---@return Epic.Task[]
function M.tasks(sessions, root)
  local children, tasks = {}, {}
  for _, session in ipairs(sessions) do
    if session.parent and delegated(session) then
      children[session.parent] = children[session.parent] or {}
      table.insert(children[session.parent], session)
    end
  end
  local function add(parent)
    table.sort(children[parent] or {}, function(a, b) return a.id < b.id end)
    for _, session in ipairs(children[parent] or {}) do
      tasks[#tasks + 1] = { session = session, state = status(session) }
      add(session.id)
    end
  end
  add(root)
  return tasks
end

local urgency = { waiting = 1, failed = 2, review = 3, working = 4, new = 5 }

---@param tasks Epic.Task[]
---@return Epic.Task[] open The ones that need the user first.
---@return Epic.Task[] finished Latest first.
function M.split(tasks)
  local open, finished, at = {}, {}, {}
  for i, task in ipairs(tasks) do
    at[task] = i
    table.insert(urgency[task.state] and open or finished, task)
  end
  table.sort(open, function(a, b)
    if a.state ~= b.state then return urgency[a.state] < urgency[b.state] end
    return at[a] < at[b]
  end)
  table.sort(finished, function(a, b)
    local first, second = a.session.updated_at or 0, b.session.updated_at or 0
    if first ~= second then return first > second end
    return at[a] > at[b]
  end)
  return open, finished
end

---@param text string
---@return string
local function name(text)
  return text:match("^# ([^\r\n]+)") or "Epic"
end

-- View -------------------------------------------------------------------

local icons = {
  waiting = ui.span("!", "warning"), failed = ui.span("!", "warning"), review = ui.span("◇", "info"),
  working = ui.span("●", "info"), new = ui.span("·", "muted"),
  done = ui.span("✓", "accent"), stopped = ui.span("■", "muted"),
}
local labels = {
  waiting = "needs you", failed = "failed", review = "in review", working = "working", new = "new",
  done = "done", stopped = "stopped",
}

---The model of a task. Nil until its agent has connected and listed them.
---@param session Naive.Session
---@return Naive.SessionOption?
local function model(session)
  for _, option in ipairs(session.options or {}) do
    if option.id == "model" then return option end
  end
end

---@param task Epic.Task
---@param width integer
---@return Naive.Span[]
local function row(task, width)
  local session = task.session
  local details, pulls, chosen = {}, github.label(session), model(session)
  -- The pull request already says that it is open.
  if task.state ~= "done" and task.state ~= "review" then details[1] = labels[task.state] end
  if pulls ~= "" then details[#details + 1] = pulls end
  -- A narrow split cuts the end first.
  if chosen then details[#details + 1] = chosen.label or chosen.value end
  details[#details + 1] = conversation.agent(session.provider)
  local room = width - 7
  -- Keep the state on a narrow split. The title can take the rest.
  local detail = naive.str.truncate(table.concat(details, " · "), math.max(0, room * 3 // 5))
  local title = naive.str.truncate(squash(conversation.title(session)),
    math.max(0, room - naive.str.width(detail) - 1))
  local gap = room - naive.str.width(title) - naive.str.width(detail)
  local urgent = task.state == "waiting" or task.state == "failed"
  return {
    ui.span("    "), icons[task.state], ui.span(" " .. title), ui.span((" "):rep(math.max(1, gap))),
    ui.span(detail, urgent and "warning" or "muted"),
  }
end

---@param tasks Epic.Task[]
---@param order string[]
---@return string[]
local function counts(tasks, order)
  local count, parts = {}, {}
  for _, task in ipairs(tasks) do count[task.state] = (count[task.state] or 0) + 1 end
  for _, state in ipairs(order) do
    if count[state] then
      parts[#parts + 1] = count[state] .. " " .. (state == "waiting" and count[state] > 1 and "need you" or labels[state])
    end
  end
  return parts
end

---@param tasks Epic.Task[]
---@return integer
function M.done(tasks)
  local count = 0
  for _, task in ipairs(tasks) do
    if task.state == "done" then count = count + 1 end
  end
  return count
end

-- Only count usage reported while the session belongs to this epic.
local function usage(event)
  local data, session = event.data, event.session
  if data.kind ~= "token_usage" or type(data.tokens) ~= "number" or data.tokens <= 0 then return end
  if not session.links[link] and not (delegated(session) and M.find(naive.sessions.list(), session.id)) then return end
  local total = (tonumber(session.links[tokens_link]) or 0) + data.tokens
  naive.sessions.set_link(session.id, tokens_link, tostring(total))
end

local function linked(event)
  local coordinator = M.find(naive.sessions.list(), event.session_id)
  if coordinator and coordinator.links[started_link] and not coordinator.links[first_link] then
    naive.sessions.set_link(coordinator.id, first_link, tostring(os.time()))
  end
end

---@param coordinator Naive.Session
---@param tasks Epic.Task[]
function M.metrics(coordinator, tasks)
  local urls, count, tokens = {}, 0, 0
  local function include(session)
    tokens = tokens + (tonumber(session.links[tokens_link]) or 0)
    for _, pull in ipairs(github.pull_requests(session)) do
      local url = pull.url:lower()
      if not urls[url] then urls[url], count = true, count + 1 end
    end
  end
  include(coordinator)
  local lead = tokens
  for _, task in ipairs(tasks) do include(task.session) end
  local parts = {}
  if count > 0 then parts[1] = count .. (count == 1 and " PR" or " PRs") end
  local start, first = tonumber(coordinator.links[started_link]), tonumber(coordinator.links[first_link])
  if start and first and first >= start then
    parts[#parts + 1] = "first link " .. ((first - start) // 60) .. "m"
  end
  local delivery = table.concat(parts, " · ")
  parts = {}
  if tokens > 0 then
    local function short(n)
      if n >= 1000000 then return ("%.2fM"):format(n / 1000000) end
      return n < 1000 and tostring(n) or ("%.1fk"):format(n / 1000)
    end
    parts[#parts + 1] = short(tokens) .. " tokens"
    if lead > 0 then parts[#parts + 1] = short(lead) .. " coordinator" end
  end
  return delivery, table.concat(parts, " · ")
end

---@param tasks Epic.Task[]
---@param asked? integer Open questions.
---@return string
local function progress(tasks, asked)
  local parts = counts(tasks, { "waiting", "failed", "review", "working" })
  table.insert(parts, 1, #tasks == 0 and "No tasks yet" or ("%d of %d done"):format(M.done(tasks), #tasks))
  if asked and asked > 0 then parts[#parts + 1] = asked .. (asked == 1 and " question" or " questions") end
  return table.concat(parts, " · ")
end

---@param buf Naive.Buffer
---@param id string
---@param label string
---@param count integer
---@param style? string
---@param children fun(buf: Naive.Buffer)
local function section(buf, id, label, count, style, children)
  if #buf > 0 then buf:line("") end
  buf:fold(id, {
    ui.span(buf:open(id) and "  ▾ " or "  ▸ ", "muted"), ui.span(label, style or "text", true),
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
  if not open then first[#first + 1] = ui.span(first[#first].text:find(" $") and "…" or " …", "muted") end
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
          buf:line({ ui.span("    "), table.unpack(line) })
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
  if parts[first] and parts[first].name == questions then
    local part = parts[first]
    section(buf, "section:" .. questions, questions, part.items, "warning", function() notes(part) end)
    first = first + 1
  end
  local open, finished = M.split(tasks)
  if #open > 0 then section(buf, "tasks", "Tasks", #open, nil, function() rows(open) end) end
  if #finished > 0 then
    local label = table.concat(counts(finished, { "done", "stopped" }), " · ")
    if #open > 0 then
      buf:fold("finished", {
        ui.span(buf:open("finished") and "  ▾ " or "  ▸ ", "muted"), ui.span(label, "muted"),
      }, function() rows(finished) end)
    else
      section(buf, "finished", label, 0, "muted", function() rows(finished) end)
    end
  end
  for i = first, #parts do
    section(buf, "section:" .. parts[i].name, parts[i].name, parts[i].items, nil, function() notes(parts[i]) end)
  end
end

---@param parts Epic.Section[]
---@return integer
local function asked(parts)
  for _, part in ipairs(parts) do
    if part.name == questions then return part.items end
  end
  return 0
end

local function edit(id)
  if not require("naive.editor").open(M.path(id)) then
    naive.notify("Set $EDITOR to edit " .. M.path(id))
  end
end

local resource = {
  open = function(uri)
    local id = uri:match("^epic://([%w-]+)$")
    local text = id and read(id)
    if not text then return end
    -- Rendering cannot list sessions or read files, so keep a copy.
    local tasks, visible, expanded = {}, false, {}
    local delivery, tokens = "", ""
    -- A task update can redraw the panel without changing any of its notes.
    -- Keep one width per resource. Folds decorate copies of the cached lines.
    local parts, lines, width = M.outline(text), {}
    local function markdown(block, indent)
      if not lines[block] then lines[block] = ui.markdown(block.text, math.max(1, width - indent)) end
      return lines[block]
    end
    local function refresh()
      local previous, before = text, tasks
      local previous_delivery, previous_tokens = delivery, tokens
      local latest = read(id)
      if latest and latest ~= text then
        text, parts, lines = latest, M.outline(latest), {}
      end
      tasks, delivery, tokens = {}, "", ""
      local sessions = naive.sessions.list()
      for _, session in ipairs(sessions) do
        if session.links[link] == id then
          tasks = M.tasks(sessions, session.id)
          delivery, tokens = M.metrics(session, tasks)
          break
        end
      end
      if previous_delivery ~= delivery or previous_tokens ~= tokens then return true end
      if previous ~= text or #before ~= #tasks then return true end
      for i, task in ipairs(tasks) do
        local old, new = before[i].session, task.session
        if before[i].state ~= task.state or old.id ~= new.id or old.updated_at ~= new.updated_at
          or old.title ~= new.title or old.provider ~= new.provider or github.label(old) ~= github.label(new) then
          return true
        end
        local a, b = model(old), model(new)
        if (a and (a.label or a.value)) ~= (b and (b.label or b.value)) then return true end
      end
    end
    local function poll()
      if not visible then return end
      if refresh() then ui.redraw() end
      naive.defer(M.poll_ms, poll)
    end
    refresh()
    return {
      title = "Epic",
      setup = function(resource)
        resource:on("visible", function()
          visible = true
          poll()
        end)
        resource:on("hidden", function() visible = false end)
        resource:on("dispose", function() visible = false end)
      end,
      render = function(win)
        local buf = ui.buffer {
          expanded = expanded,
          default_open = function(key)
            local title = key:match("^section:(.*)$")
            return key == "tasks" or title ~= nil and not M.folded[title]
          end,
        }
        if width ~= win.width then width, lines = win.width, {} end
        contents(buf, parts, tasks, win.width, markdown)
        buf:map("e", function() edit(id) end)
        buf:map("q", function() naive.windows.close(win.id) end)
        local room = math.max(0, win.width - 4)
        local function detail(line) return { ui.span("  " .. naive.str.truncate(line, room), "muted") } end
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
            key = "epic", title = "Epic",
            on_activate = function(item)
              if item.session then return naive.sessions.focus(item.session) end
              local fold = item.fold or item.toggle
              if fold then return buf:toggle(fold) end
            end,
          },
          ui.text({ { ui.span("  Enter open or fold · e edit notes · q close", "muted") } }, { key = "help", height = 1 }),
        }
      end,
    }
  end,
  save = function() return true end,
  restore = function() return { split = "right", collapse_below = 100 } end,
}

-- Start ------------------------------------------------------------------

---@param title string
---@param items? {section: string, text: string}[]
---@return string? id
---@return string? reason
local function create(title, items)
  local heading = naive.str.truncate(squash(title), 64)
  local notes = "# " .. heading .. "\n"
  if heading ~= squash(title) then notes = notes .. "\n" .. title .. "\n" end
  for _, section in ipairs(M.sections) do notes = notes .. "\n## " .. section .. "\n" end
  for _, item in ipairs(items or {}) do notes = M.edit(notes, item.section, item.text) end
  local id = ("%s-%06x"):format(os.date("%Y%m%d-%H%M%S"), math.random(0, 0xffffff))
  local saved, reason = write(id, notes)
  if saved then return id end
  return nil, reason
end

---@return Naive.Session?
local function active()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then return session end
  end
end

---@param text string
local function start(text)
  local session = active()
  if not session then return naive.notify("Open a session in the project first") end
  if M.find(naive.sessions.list(), session.id) then
    return naive.notify("This session already belongs to an epic · :epics")
  end
  -- The composer has not cleared a /epic prompt yet.
  local draft = naive.sessions.draft(session.id)
  local empty = not draft:find("%S") or draft:find("^/epic%s") or draft == "/epic"
  local id = session.id

  if not session.saved and not session.busy and not session.queued then
    if text == "" then return naive.notify("Usage: :epic <what you want done>") end
    if not empty then return naive.notify("Send or clear the draft first") end
    local epic, reason = create(text)
    if not epic then return naive.notify("Could not save the epic · " .. tostring(reason)) end
    naive.sessions.set_link(id, link, epic)
    naive.sessions.set_link(id, started_link, tostring(os.time()))
    return naive.defer(0, function()
      naive.sessions.set_draft(id, text)
      naive.defer(0, function() naive.sessions.submit(id) end)
    end)
  end

  -- The agent knows the conversation, so let it write the notes.
  if naive.g.mcp == false then return naive.notify("Epics need the Naive tools · naive.g.mcp") end
  local prompt = "Turn this work into an epic" .. (text ~= "" and ": " .. text or ".")
  if session.busy then
    if not session.steerable then return naive.notify("Wait for the current turn to finish") end
    return naive.sessions.steer(id, prompt)
  end
  if session.queued then return naive.notify("Wait for the first prompt to start") end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then naive.sessions.load(id) end
  if not naive.sessions.turns(id, { last = 1, items = 0 }) then
    return naive.notify("Could not load this conversation")
  end
  naive.defer(0, function() naive.sessions.follow_up(id, prompt) end)
end

local function show()
  local sessions, epics = naive.sessions.list(), {}
  for _, session in ipairs(sessions) do
    if session.active then
      local _, id = M.find(sessions, session.id)
      if id then
        if not read(id) then return naive.notify("Notes not found · " .. M.path(id)) end
        return naive.windows.open(naive.resources.get_or_create { uri = "epic://" .. id },
          { split = "right", reuse = true, collapse_below = 100 })
      end
    end
    if session.links[link] then epics[#epics + 1] = session end
  end
  if #epics == 0 then return naive.notify("No epics yet · :epic <what you want done>") end
  naive.ui.select(epics, {
    prompt = "Epics", action = "open",
    format_item = function(session)
      return conversation.title(session), session.project .. " · " .. progress(M.tasks(sessions, session.id))
    end,
  }, function(session)
    if session then naive.sessions.focus(session.id) end
  end)
end

-- Mark the coordinator in the sidebar. Finished tasks leave that list, so the
-- count is the only trace of them there. The rows below show what needs you.
---@param session Naive.Session
---@param sessions Naive.Session[]
local function decorate(session, sessions)
  if not session.links[link] then return end
  local tasks = M.tasks(sessions, session.id)
  return { mark = ui.span("◆", "info"), detail = #tasks > 0 and ("%d/%d"):format(M.done(tasks), #tasks) or nil }
end

-- Agents -----------------------------------------------------------------

---@param ctx Naive.AgentContext
---@return string?
local function instruct(ctx)
  if ctx.links[link] then return ctx.tools.update_epic and guide(M.coordinator, "coordinator", ctx.cwd) .. "\n\n" .. M.staffing() end
  if ctx.tools.start_epic and ctx.links["naive:subagent"] ~= "spawn" then return M.offer end
end

---@param text string
---@return string
local function shortened(text)
  if #text <= M.context_bytes then return text end
  return text:sub(1, utf8.offset(text, 0, M.context_bytes + 1) - 1) .. "\n[… truncated, call read_epic with full=true …]"
end

-- A task starts without its parent's conversation, so its first prompt has the
-- notes. Later prompts of the coordinator and its tasks have what changed.
---@param event Naive.SubmitEvent
local function inform(event)
  local session = event.session
  if event.cancelled or not (delegated(session) or session.links[link]) then return end
  local _, id = M.find(naive.sessions.list(), session.id)
  local notes = id and read(id)
  if not notes then return end
  local known, context = session.links[known_link], nil
  local changes, now = M.changes(known or "", notes)
  if delegated(session) and not session.saved then
    context = guide(M.task, "task", session.cwd) .. "\n\nThe notes at the start, for reference:\n> " .. shortened(notes):gsub("\n*$", ""):gsub("\n", "\n> ")
  elseif known and changes then
    context = "The notes of this epic changed since you last saw them:\n" .. shortened(changes)
  end
  if now ~= known then naive.sessions.set_link(session.id, known_link, now) end
  if context then event.context = event.context and event.context .. "\n\n" .. context or context end
end

-- A decision can change what a running task should do, so do not wait for its
-- next turn. Several changes in a row arrive together.
local decided = {}
local function announce()
  local epics, sessions = decided, naive.sessions.list({ writable = true })
  decided = {}
  for _, coordinator in ipairs(sessions) do
    local id = coordinator.links[link]
    local notes = id and epics[id] and read(id)
    for _, task in ipairs(notes and M.tasks(sessions, coordinator.id) or {}) do
      local session = task.session
      local known = session.links[known_link]
      local changes, now = M.changes(known or "", notes, "Decisions")
      if known and changes and session.busy and session.steerable and session.links["naive:report"] == "pending" then
        local sent = pcall(require("naive.delegation").send, { session = coordinator.id }, {
          session_id = session.uuid,
          message = "The decisions of this epic changed. Check whether they affect your task, and continue.\n" .. shortened(changes),
        })
        -- Otherwise its next prompt has them.
        if sent then naive.sessions.set_link(session.id, known_link, now) end
      end
    end
  end
end

---@param ctx Naive.AgentContext
---@return Naive.Session coordinator
---@return string id
---@return string notes
---@return Naive.Session[] sessions
local function current(ctx)
  local sessions = naive.sessions.list()
  local coordinator, id = M.find(sessions, ctx.session)
  assert(coordinator and id, "This session is not part of an epic")
  return coordinator, id, assert(read(id), "The notes of this epic are missing"), sessions
end

---@param section any
---@return string
local function known(section)
  for _, name in ipairs(M.sections) do
    if name == section then return name end
  end
  error("Expected a section: " .. table.concat(M.sections, ", "))
end

-- Agents tend to file reports and leftover work as notes. Refuse what does not
-- fit in a glance and say where it belongs.
---@param section string
---@param text string
---@return string
local function brief(section, text)
  local size = utf8.len(squash(text)) or #text
  assert(size <= M.item_chars, ("This item has %d characters and the limit is %d. Write one sentence with the outcome. "
    .. "Results and details stay in the task, its pull request or a document."):format(size, M.item_chars))
  assert(section ~= questions or text:find("[?？]"), "Open questions only takes a question for the user. "
    .. "Work that is left goes in Plan, and what you can settle yourself in Decisions.")
  return text
end

---@param value any
---@param label string
---@return string
local function filled(value, label)
  assert(type(value) == "string" and value:find("%S"), "Invalid " .. label)
  return value
end

-- The options are part of what the tools tell agents, so `setup` adds them again.
local function register()
  local function add(name, spec)
    naive.tools.remove(name)
    naive.tools.register(name, spec)
  end

  add("start_epic", {
    description = "Turn this session into the coordinator of an epic. Its earlier tasks become part of it.",
    input_schema = {
      type = "object", required = { "title" }, additionalProperties = false,
      properties = {
        title = { type = "string", description = "The outcome in a few words." },
        items = {
          type = "array",
          description = ("What this conversation already settled and what remains. One sentence of at most %d characters each."):format(M.item_chars),
          items = {
            type = "object", required = { "section", "text" }, additionalProperties = false,
            properties = { section = { type = "string", enum = M.sections }, text = { type = "string" } },
          },
        },
      },
    },
    run = function(ctx, args)
      for key in pairs(args) do assert(key == "title" or key == "items", "Unknown argument: " .. key) end
      filled(args.title, "title")
      assert(args.items == nil or type(args.items) == "table", "Invalid items")
      for _, item in ipairs(args.items or {}) do
        assert(type(item) == "table", "Invalid items")
        known(item.section)
        brief(item.section, filled(item.text, "text"))
      end
      assert(not M.find(naive.sessions.list(), ctx.session), "This session already belongs to an epic")
      assert(ctx.links["naive:subagent"] ~= "spawn", "A delegated task cannot start an epic")
      local id = assert(create(args.title, args.items))
      naive.sessions.set_link(ctx.session, link, id)
      naive.sessions.set_link(ctx.session, started_link, tostring(os.time()))
      naive.sessions.set_link(ctx.session, known_link, (select(2, M.changes("", assert(read(id))))))
      -- A running conversation only gets new instructions when it restarts.
      return {
        notes = read(id), instructions = guide(M.coordinator, "coordinator", ctx.cwd) .. "\n\n" .. M.staffing(),
        next = "Tell the user what you noted and which tasks you propose. Wait for their answer before you delegate.",
      }
    end,
  })

  add("read_epic", {
    description = "Read open tasks and unseen note changes. Use full=true to recover all notes and find past owners.",
    input_schema = {
      type = "object", additionalProperties = false, properties = { full = { type = "boolean" } },
    },
    run = function(ctx, args)
      for key, value in pairs(args) do assert(key == "full" and type(value) == "boolean", "Expected full boolean") end
      local coordinator, _, notes, sessions = current(ctx)
      local rows = naive.json.decode("[]")
      local tasks = M.tasks(sessions, coordinator.id)
      for _, task in ipairs(tasks) do
        if args.full or urgency[task.state] then
          local pulls, chosen = github.label(task.session), model(task.session)
          rows[#rows + 1] = {
            session_id = task.session.uuid, title = conversation.title(task.session), agent = task.session.provider,
            model = chosen and chosen.value or nil,
            state = task.state, pull_requests = pulls ~= "" and pulls or nil,
          }
        end
      end
      local seen = ctx.links[known_link]
      local changes, now = M.changes(seen or "", notes)
      if seen ~= now then naive.sessions.set_link(ctx.session, known_link, now) end
      local full_notes = args.full or not seen
      return {
        tasks = rows, omitted = #tasks - #rows, notes = full_notes and notes or nil,
        changes = not full_notes and changes or nil,
        staffing = args.full and coordinator.id == ctx.session and M.staffing() or nil,
      }
    end,
  })

  add("update_epic", {
    description = "Add or remove one item in the notes of the epic that this session works on. Pass both to replace an item.",
    input_schema = {
      type = "object", required = { "section" }, additionalProperties = false,
      properties = {
        section = { type = "string", enum = M.sections },
        add = {
          type = "string",
          description = ("One sentence of at most %d characters. Include the reason for a decision and your recommendation for a question."):format(M.item_chars),
        },
        remove = { type = "string", description = "Exact text of an existing item, without its bullet." },
      },
    },
    run = function(ctx, args)
      known(args.section)
      for key, value in pairs(args) do
        assert(key == "section" or key == "add" or key == "remove", "Unknown argument: " .. key)
        filled(value, key)
      end
      assert(args.add or args.remove, "Expected add or remove")
      if args.add then brief(args.section, args.add) end
      -- Read again on every call. Another task or the user may have edited it.
      local _, id, notes = current(ctx)
      local edited = M.edit(notes, args.section, args.add, args.remove)
      assert(write(id, edited))
      naive.sessions.set_link(ctx.session, known_link, learned(ctx.links[known_link], notes, edited))
      if args.section == "Decisions" and args.add then
        decided[id] = true
        naive.defer(2000, announce, true)
      end
      return { section = args.section, updated = true }
    end,
  })
end

-- Setup ------------------------------------------------------------------

local options = {
  directory = "string", sections = "table", order = "table", folded = "table",
  item_chars = "number", context_bytes = "number", poll_ms = "number", preferences = "string",
  coordinator = "string", offer = "string", task = "string", watch = "table",
}
local enabled = false

function M.is_enabled() return enabled end

---Turn epics on, with any of the options at the top of this file. Call it
---again to change them.
---@param opts? table
function M.setup(opts)
  for name, value in pairs(opts or {}) do
    assert(options[name], "Unknown epic option: " .. tostring(name))
    assert(type(value) == options[name], ("Expected a %s for the epic option %s"):format(options[name], name))
  end
  for name, value in pairs(opts or {}) do M[name] = value end
  if enabled then return register() end
  naive.resources.register("epic", resource)
  naive.commands.add("epic", function(text) start(text and squash(text) or "") end,
    { desc = "Turn this session into an epic", args = "optional" })
  naive.commands.add("epics", show, { desc = "Show the tasks and notes of an epic" })
  register()
  organize.decorators.epic = decorate
  naive.instructions.add("epic", instruct)
  local group = naive.group("epic", { clear = true })
  group:on("session.signal", usage, { desc = "Count reported tokens for each epic session" })
  group:on("github.link", linked, { desc = "Record the first pull request linked in an epic" })
  group:on("session.before_submit", inform, { desc = "Give each task the notes of its epic" })
  enabled = true
end

return M
