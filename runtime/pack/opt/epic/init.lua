-- Coordinate tasks and share notes
local github = require("naive.github")

local M = {
  directory = naive.paths.data() .. "/epics",
  sections = { "Plan", "Decisions", "Open questions", "Reviews" },
  order = { "Open questions", "Reviews", "Plan" },
  folded = { Decisions = true },
  item_chars = 240,
  preferences = nil, ---@type string? How you want tasks delegated, such as the agent and model for each kind of work.
  context_bytes = 16000,
  poll_ms = 1000,
}

M.links = {
  notes = "epic:notes",
  known = "naive:epic:known",
  tokens = "naive:epic:tokens",
  started = "naive:epic:started",
  first_pr = "naive:epic:first_pr",
}
M.questions = "Open questions"
M.reviews = "Reviews"
local link = M.links.notes

---@param session Naive.Session
---@return boolean
function M.delegated(session) return session.links["naive:subagent"] == "spawn" end

local decision_guide = [[Use Open questions only for a concrete choice that requires the user's judgment. If you can investigate or safely choose a reasonable default within scope, do that and record the outcome in Decisions. Keep comments in chat, progress in Plan and evidence for inspection in Reviews. For each necessary choice, ask one question, name the work waiting on it in blocks and give a recommendation. When offering options, copy one label exactly as the recommendation. Continue independent work.]]

M.coordinator = [[
This session coordinates an epic, which is work that can take days. Its notes outlive this conversation.
- Delegate one independent deliverable per owner with delegate_task. Give it acceptance criteria and the authorized scope. Keep implementation, tests, fixes, publication and CI together. Use isolation="worktree" for overlapping edits.
- Use send_message with the owner's session_id for follow-ups. If PR ownership is unclear, look up its URL with search_sessions before assigning it. A new session costs quota and loses context.
- Act on results, blockers and newly unblocked dependencies. Note changes and task results arrive automatically. Read the epic only for missing context. End your turn while owners work.
- Check results against acceptance criteria. Reuse evidence for unchanged code and inputs. Ask before merging.

Keep the notes current with update_epic. The user reads them at a glance, so write one sentence per item.
- Plan: one deliverable per item. Include its acceptance check, e.g. "[ ] Export — frames match the preview". Replace the same item with [~] while working, [!] with the blocker, and [x] only after verification. Keep completed items for the total.
- Decisions: what was settled and why. Replace a decision that changed.
- ]] .. decision_guide .. "\n" .. [[
- Reviews: only results the user needs to inspect. Include Markdown links to the comparison, video or PR. Remove a review after it is resolved.
- Keep one request per choice or review. Leave it with the session that raised it. When the user answers in chat or from the epic, record settled choices in Decisions and remove the matching request. Keep unresolved questions open.]]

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
Own this epic deliverable through verification and any authorized publication and CI fixes. Stay within the prompt. Reuse valid checks and rerun those affected by changes. Use update_epic for cross-task decisions and Reviews with Markdown links to evidence. ]] .. decision_guide .. [[ Remove resolved requests after replies and record settled decisions. Do not repeat existing requests. Escalate blockers promptly. Give one concise result with evidence, PR and remaining risks. Naive sends note changes automatically.]]

M.watch = {
  coordinator = "A task that opens a pull request watches it and fixes its checks. You hear when they pass or when the task is stuck.",
  task = "If you open a pull request, call watch_pull_request, so that you fix its checks yourself.",
}

---@param id string
---@return string
function M.path(id)
  assert(id:match("^[%w-]+$"), "Invalid epic")
  return M.directory .. "/" .. id .. ".md"
end

---Text on a single line.
---@param text string
---@return string
function M.squash(text) return (text:gsub("%s+", " "):gsub("^ ", ""):gsub(" $", "")) end

local squash = M.squash

---@param text string
---@return string[]
local function split(text)
  local lines = {}
  for line in (text:gsub("\n*$", "\n")):gmatch("(.-)\r?\n") do lines[#lines + 1] = line end
  return lines
end

function M.request(section)
  return section == M.questions or section == M.reviews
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
  if add and M.request(section) then
    for i = first + 1, last do
      local item = lines[i]:match("^[-*] (.*)$")
      if item and squash(item) == squash(add) then
        assert(not remove or squash(remove) == squash(add), "That request is already open")
        return text
      end
    end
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


---@param text string
---@return string
local function fingerprint(text)
  local hash = 5381
  for i = 1, #text do hash = (hash * 33 + text:byte(i)) & 0xffffffff end
  return ("%08x"):format(hash)
end

function M.request_key(section, text)
  return "naive:epic:request:" .. section .. ":" .. squash(text)
end

M.anchor = fingerprint

function M.state(text)
  local state = text:match("^%[([ xX~!])%]%s+%S")
  return state and state:lower()
end

function M.progress(parts)
  local total, done, busy, blocked, tracked = 0, 0, 0, 0, false
  for _, part in ipairs(parts) do
    if part.name == "Plan" then
      for _, block in ipairs(part.blocks) do
        if block.item then
          local state = M.state(block.text)
          total = total + 1
          if state then tracked = true end
          if state == "x" then done = done + 1 end
          if state == "~" then busy = busy + 1 end
          if state == "!" then blocked = blocked + 1 end
        end
      end
    end
  end
  if not tracked then return end
  local summary = { ("%d/%d deliverables"):format(done, total), (total - done) .. " left" }
  if busy > 0 then summary[#summary + 1] = busy .. " active" end
  if blocked > 0 then summary[#summary + 1] = blocked .. " blocked" end
  return table.concat(summary, " · ")
end

---@param notes string
---@param only? string Section.
---@return {id: string, section: string, text: string}[]
function M.pieces(notes, only)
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
  for _, piece in ipairs(M.pieces(notes, only)) do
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
    if not M.delegated(session) then return end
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
    if session.parent and M.delegated(session) then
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

---Whether a task still needs somebody.
---@param task Epic.Task
---@return boolean
function M.unfinished(task) return urgency[task.state] ~= nil end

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

---@param tasks Epic.Task[]
---@return integer
function M.done(tasks)
  local count = 0
  for _, task in ipairs(tasks) do
    if task.state == "done" then count = count + 1 end
  end
  return count
end

---The model of a task. Nil until its agent has connected and listed them.
---@param session Naive.Session
---@return Naive.SessionOption?
function M.model(session)
  for _, option in ipairs(session.options or {}) do
    if option.id == "model" then return option end
  end
end

---@param coordinator Naive.Session
---@param tasks Epic.Task[]
function M.metrics(coordinator, tasks)
  local urls, pulls, tokens = {}, {}, 0
  local rank = { linked = 1, open = 2, closed = 3, merged = 4 }
  local function include(session)
    tokens = tokens + (tonumber(session.links[M.links.tokens]) or 0)
    for _, pull in ipairs(github.pull_requests(session)) do
      local url = pull.url:lower()
      local old = urls[url]
      if not old or (rank[pull.state] or 0) > (rank[old.state] or 0) then
        pull.owner = session.uuid
        urls[url] = pull
      end
    end
  end
  include(coordinator)
  local lead = tokens
  for _, task in ipairs(tasks) do include(task.session) end
  local parts = {}
  for _, pull in pairs(urls) do pulls[#pulls + 1] = pull end
  local order = { open = 1, linked = 2, merged = 3, closed = 4 }
  local function priority(pull) return pull.conflicting and 0 or order[pull.state] or 5 end
  table.sort(pulls, function(a, b)
    if priority(a) ~= priority(b) then return priority(a) < priority(b) end
    if a.number ~= b.number then return tonumber(a.number) > tonumber(b.number) end
    return a.url < b.url
  end)
  if #pulls > 0 then
    parts[1] = #pulls .. (#pulls == 1 and " PR" or " PRs")
    local counts = {}
    for _, pull in ipairs(pulls) do
      local state = pull.conflicting and "conflicting" or pull.state
      counts[state] = (counts[state] or 0) + 1
    end
    for _, state in ipairs({ "conflicting", "open", "linked", "merged", "closed" }) do
      if counts[state] then parts[#parts + 1] = counts[state] .. " " .. state end
    end
  end
  local start, first = tonumber(coordinator.links[M.links.started]), tonumber(coordinator.links[M.links.first_pr])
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
  return delivery, table.concat(parts, " · "), pulls
end

local options = {
  directory = "string", sections = "table", order = "table", folded = "table",
  item_chars = "number", context_bytes = "number", poll_ms = "number", preferences = "string",
  coordinator = "string", offer = "string", task = "string", watch = "table",
}

---Change any of the options at the top of this file.
---@param opts? table
function M.configure(opts)
  for name, value in pairs(opts or {}) do
    assert(options[name], "Unknown epic option: " .. tostring(name))
    assert(type(value) == options[name], ("Expected a %s for the epic option %s"):format(options[name], name))
  end
  for name, value in pairs(opts or {}) do M[name] = value end
end

M.enabled = {}

function M.is_enabled()
  return (naive.role == "daemon" or M.enabled.client == true) and (naive.role == "client" or M.enabled.daemon == true)
end

---Turn epics on. Call it again to change the options.
---@param opts? table
function M.setup(opts)
  naive.on_client(function() require("naive.epic.client").setup(opts) end)
  naive.on_daemon(function() require("naive.epic.daemon").setup(opts) end)
end

return M
