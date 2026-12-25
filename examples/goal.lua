-- Run with: naive --config examples/goal.lua
-- :goal Move login to the new API   starts a session that plans and delegates.
-- :goal                             shows its tasks and notes.
--
-- A goal is a link on its coordinator, so it survives a restart. Every session
-- delegated below the coordinator belongs to it. The notes are a Markdown file
-- that you and the agents can edit.
local ui = require("naive.ui")
local conversation = require("naive.conversation")
local checkouts = require("naive.checkouts")
local github = require("naive.github")

local M = {
  directory = require("naive.paths").data() .. "/goals",
  sections = { "Plan", "Decisions", "Open questions" },
  context_bytes = 16000, -- Notes sent to each new task.
  poll_ms = 1000, -- How often a visible goal checks its tasks and file.
}

local link = "goal:notes"

-- Delegated work, unlike a side chat or a subagent of the provider.
---@param session Naive.Session
---@return boolean
local function delegated(session) return session.links["naive:subagent"] == "spawn" end

M.coordinator = [[
This session coordinates a goal that can take days. Its notes outlive this conversation.
- Call read_goal before you plan and when you return to the goal. It returns the notes and the state of every task.
- Keep the plan, decisions and open questions current with update_goal. Remove plan items once they are done.
- Delegate the implementation with delegate_task instead of editing files yourself. Use isolation="worktree" when tasks could edit the same files. Each task starts with the goal notes, so describe only its own work.
- Prefer a few independent tasks. Each one uses the user's quota.
- Review each result before you build on it. Ask the user before merging a pull request and when an open question blocks the work.]]

M.task = [[
This task is part of a larger goal. Do only the task in the prompt. Record decisions that affect other tasks with update_goal. Call read_goal for the latest notes. These are the notes at the start, for reference.]]

-- Notes ------------------------------------------------------------------

---@param id string
---@return string
function M.path(id)
  -- The ID can come from a goal:// URI.
  assert(id:match("^[%w-]+$"), "Invalid goal")
  return M.directory .. "/" .. id .. ".md"
end

---@param id string
---@return string?
local function read(id)
  local file <close> = io.open(M.path(id), "rb")
  return file and file:read("a")
end

-- Replace the file at once, so an editor never sees half of it.
---@param id string
---@param text string
---@return boolean? written
---@return string? reason
local function write(id, text)
  local path = M.path(id)
  local partial = path .. ".partial"
  local file, reason = io.open(partial, "wb")
  if not file then return nil, reason end
  local written, failed = file:write(text)
  local closed, unclosed = file:close()
  if not (written and closed) then
    os.remove(partial)
    return nil, failed or unclosed
  end
  return os.rename(partial, path)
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
    assert(found, "No such item in " .. section .. ". Call read_goal for its exact text.")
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

-- Sessions ---------------------------------------------------------------

---The coordinator of a session, which can be the session itself.
---@param sessions Naive.Session[]
---@param id Naive.SessionId
---@return Naive.Session? coordinator
---@return string? goal
function M.find(sessions, id)
  local by_id = {}
  for _, session in ipairs(sessions) do by_id[session.id] = session end
  local session = by_id[id]
  while session do
    if session.links[link] then return session, session.links[link] end
    session = by_id[session.parent]
  end
end

---@class Goal.Task
---@field session Naive.Session
---@field depth integer
---@field state "waiting"|"working"|"failed"|"stopped"|"done"|"new"

local states = {
  needs_input = "waiting", error = "failed", interrupted = "stopped", done = "done", saved = "done",
  preparing = "working", sending = "working", working = "working", loading = "working",
}

---Delegated sessions below a coordinator, each one after its parent.
---@param sessions Naive.Session[]
---@param root Naive.SessionId
---@return Goal.Task[]
function M.tasks(sessions, root)
  local children, tasks = {}, {}
  for _, session in ipairs(sessions) do
    if session.parent and delegated(session) then
      children[session.parent] = children[session.parent] or {}
      table.insert(children[session.parent], session)
    end
  end
  local function add(parent, depth)
    table.sort(children[parent] or {}, function(a, b) return a.id < b.id end)
    for _, session in ipairs(children[parent] or {}) do
      local state = session.queued and "working" or states[session.status] or "new"
      tasks[#tasks + 1] = { session = session, depth = depth, state = state }
      add(session.id, depth + 1)
    end
  end
  add(root, 0)
  return tasks
end

---@param text string
---@return string
local function name(text)
  return text:match("^# ([^\r\n]+)") or "Goal"
end

-- View -------------------------------------------------------------------

local icons = {
  waiting = ui.span("!", "warning"), failed = ui.span("!", "warning"), working = ui.span("●", "info"),
  done = ui.span("✓", "accent"), stopped = ui.span("■", "muted"), new = ui.span("·", "muted"),
}
local labels = { waiting = "needs you", failed = "failed", working = "working", stopped = "stopped", new = "new" }

---@param task Goal.Task
---@param width integer
---@return Naive.Span[]
local function row(task, width)
  local session = task.session
  local details = { conversation.agent(session.provider), labels[task.state] }
  local pulls = github.label(session)
  if pulls ~= "" then details[#details + 1] = pulls end
  local indent = string.rep("  ", math.min(task.depth, 3))
  local room = width - naive.str.width(indent) - 5
  -- Keep the state on a narrow split. The title can take the rest.
  local detail = naive.str.truncate(table.concat(details, " · "), math.max(0, room // 2))
  local title = naive.str.truncate(squash(conversation.title(session)),
    math.max(0, room - naive.str.width(detail) - 1))
  local gap = room - naive.str.width(title) - naive.str.width(detail)
  local urgent = task.state == "waiting" or task.state == "failed"
  return {
    ui.span("  " .. indent), icons[task.state], ui.span(" " .. title), ui.span((" "):rep(math.max(1, gap))),
    ui.span(detail, urgent and "warning" or "muted"),
  }
end

---Notes without the title and the sections that are still empty.
---@param text string
---@return string
function M.body(text)
  local kept, heading = {}, nil
  for i, line in ipairs(split(text)) do
    if line:find("^## ") then
      heading = line
    elseif not (i == 1 and line:find("^# ")) then
      if heading and line:find("%S") then
        if #kept > 0 and kept[#kept] ~= "" then kept[#kept + 1] = "" end
        table.move({ heading, "" }, 1, 2, #kept + 1, kept)
        heading = nil
      end
      if not heading and (line:find("%S") or #kept > 0 and kept[#kept] ~= "") then kept[#kept + 1] = line end
    end
  end
  return (table.concat(kept, "\n"):gsub("\n+$", ""))
end

---@param tasks Goal.Task[]
---@return string
local function progress(tasks)
  if #tasks == 0 then return "No tasks yet" end
  local count = {}
  for _, task in ipairs(tasks) do count[task.state] = (count[task.state] or 0) + 1 end
  local parts = { ("%d of %d done"):format(count.done or 0, #tasks) }
  for _, state in ipairs({ "waiting", "failed", "working" }) do
    if count[state] then
      local label = state == "waiting" and count[state] > 1 and "need you" or labels[state]
      parts[#parts + 1] = count[state] .. " " .. label
    end
  end
  return table.concat(parts, " · ")
end

local function edit(id)
  if not require("naive.editor").open(M.path(id)) then
    naive.notify("Set $EDITOR to edit " .. M.path(id))
  end
end

naive.resources.register("goal", {
  open = function(uri)
    local id = uri:match("^goal://([%w-]+)$")
    local text = id and read(id)
    if not text then return end
    -- Rendering cannot list sessions or read files, so keep a copy.
    local tasks, visible = {}, false
    local function refresh()
      text, tasks = read(id) or text, {}
      local sessions = naive.sessions.list()
      for _, session in ipairs(sessions) do
        if session.links[link] == id then tasks = M.tasks(sessions, session.id) end
      end
    end
    local function poll()
      if not visible then return end
      refresh()
      naive.defer(M.poll_ms, poll)
    end
    refresh()
    return {
      title = "Goal",
      setup = function(resource)
        resource:on("visible", function()
          visible = true
          poll()
        end)
        resource:on("hidden", function() visible = false end)
        resource:on("dispose", function() visible = false end)
      end,
      render = function(win)
        local buf = ui.buffer()
        for _, task in ipairs(tasks) do
          buf:line(row(task, win.width), { id = "task:" .. task.session.uuid, session = task.session.id })
        end
        if #tasks > 0 then buf:line("") end
        for _, line in ipairs(ui.markdown(M.body(text), math.max(1, win.width - 4))) do
          table.insert(line, 1, ui.span("  "))
          buf:line(line)
        end
        buf:map("e", function() edit(id) end)
        buf:map("q", function() naive.windows.close(win.id) end)
        return ui.column {
          ui.text({
            { ui.span("  " .. naive.str.truncate(name(text), math.max(0, win.width - 4)), "info", true) },
            { ui.span("  " .. progress(tasks), "muted") }, "",
          }, { key = "heading", height = 3 }),
          buf:view {
            key = "goal", title = "Goal",
            on_activate = function(item)
              if item.session then naive.sessions.focus(item.session) end
            end,
          },
          ui.text({ { ui.span("  Enter open task · e edit notes · q close", "muted") } }, { key = "help", height = 1 }),
        }
      end,
    }
  end,
  save = function() return true end,
  restore = function() return { split = "right", collapse_below = 100 } end,
})

-- Commands ---------------------------------------------------------------

-- A session without a prompt can become the coordinator. Its worktree may not
-- exist yet, so another session could not start from it.
---@param session Naive.Session
---@return boolean
local function unused(session)
  local draft = naive.sessions.draft(session.id)
  return not (session.saved or session.busy or session.queued or session.send_failed or session.parent)
    and (not draft:find("%S") or draft:find("^/goal%s") ~= nil)
end

---@param text string
local function start(text)
  local session
  for _, candidate in ipairs(naive.sessions.list()) do
    if candidate.active then session = candidate end
  end
  if not session then return naive.notify("Open a session in the project first") end

  local title = naive.str.truncate(squash(text), 64)
  local notes = "# " .. title .. "\n"
  if title ~= squash(text) or text:find("\n") then notes = notes .. "\n" .. text .. "\n" end
  for _, section in ipairs(M.sections) do notes = notes .. "\n## " .. section .. "\n" end

  local id = ("%s-%06x"):format(os.date("%Y%m%d-%H%M%S"), math.random(0, 0xffffff))
  local saved, reason = write(id, notes)
  if not saved then
    naive.system({ "mkdir", "-p", M.directory }, { cwd = "/", timeout = 5000 })
    saved, reason = write(id, notes)
  end
  if not saved then return naive.notify("Could not save the goal · " .. tostring(reason)) end

  if unused(session) then
    naive.sessions.set_link(session.id, link, id)
    -- Wait until the composer has cleared a /goal prompt.
    return naive.defer(0, function()
      naive.sessions.set_draft(session.id, text)
      naive.defer(0, function() naive.sessions.submit(session.id) end)
    end)
  end
  -- It takes the agent and options of this session, but not its conversation.
  naive.sessions.create({
    parent = session.id, detached = true, prepare = checkouts.create ~= checkouts.directory,
    title = title, prompt = text, links = { [link] = id },
  }, function(created, failure)
    if created then return end
    os.remove(M.path(id))
    naive.notify("Could not start the goal · " .. tostring(failure))
  end)
end

local function show()
  local sessions, goals = naive.sessions.list(), {}
  for _, session in ipairs(sessions) do
    if session.active then
      local _, id = M.find(sessions, session.id)
      if id then
        if not read(id) then return naive.notify("Notes not found · " .. M.path(id)) end
        return naive.windows.open(naive.resources.get_or_create { uri = "goal://" .. id },
          { split = "right", reuse = true, collapse_below = 100 })
      end
    end
    if session.links[link] then goals[#goals + 1] = session end
  end
  if #goals == 0 then return naive.notify("Usage: :goal <what you want done>") end
  naive.ui.select(goals, {
    prompt = "Goals", action = "open",
    format_item = function(session)
      return conversation.title(session), session.project .. " · " .. progress(M.tasks(sessions, session.id))
    end,
  }, function(session)
    if session then naive.sessions.focus(session.id) end
  end)
end

naive.commands.add("goal", function(text)
  if text and text:find("%S") then return start(text) end
  show()
end, { desc = "Start a goal or show its tasks and notes", args = "optional" })

-- Agents -----------------------------------------------------------------

naive.instructions.add("goal", function(ctx)
  if ctx.links[link] and ctx.tools.update_goal then return M.coordinator end
end)

-- A task starts without its parent's conversation. Later prompts can rely on
-- its own history, and on read_goal for what changed since.
naive.group("goal", { clear = true }):on("session.before_submit", function(event)
  local session = event.session
  if session.saved or not delegated(session) then return end
  local _, id = M.find(naive.sessions.list(), session.id)
  local notes = id and read(id)
  if not notes then return end
  if #notes > M.context_bytes then
    notes = notes:sub(1, utf8.offset(notes, 0, M.context_bytes + 1) - 1) .. "\n[… truncated, call read_goal …]"
  end
  local context = M.task .. "\n> " .. notes:gsub("\n*$", ""):gsub("\n", "\n> ")
  event.context = event.context and event.context .. "\n\n" .. context or context
end, { desc = "Give each task the notes of its goal" })

---@param ctx Naive.AgentContext
---@return Naive.Session coordinator
---@return string id
---@return string notes
---@return Naive.Session[] sessions
local function current(ctx)
  local sessions = naive.sessions.list()
  local coordinator, id = M.find(sessions, ctx.session)
  assert(coordinator and id, "This session is not part of a goal")
  return coordinator, id, assert(read(id), "The notes of this goal are missing"), sessions
end

naive.tools.register("read_goal", {
  description = "Read the notes of the goal that this session works on and the state of its tasks.",
  run = function(ctx, args)
    assert(next(args) == nil, "This tool takes no arguments")
    local coordinator, _, notes, sessions = current(ctx)
    local rows = naive.json.decode("[]")
    for _, task in ipairs(M.tasks(sessions, coordinator.id)) do
      local pulls = github.label(task.session)
      rows[#rows + 1] = {
        session_id = task.session.uuid, title = conversation.title(task.session), agent = task.session.provider,
        state = task.state, pull_requests = pulls ~= "" and pulls or nil,
      }
    end
    return { notes = notes, tasks = rows }
  end,
})

naive.tools.register("update_goal", {
  description = "Add or remove one item in the notes of the goal that this session works on. Pass both to replace an item.",
  input_schema = {
    type = "object", required = { "section" }, additionalProperties = false,
    properties = {
      section = { type = "string", enum = M.sections },
      add = { type = "string", description = "One short item. Include the reason for a decision." },
      remove = { type = "string", description = "Exact text of an existing item, without its bullet." },
    },
  },
  run = function(ctx, args)
    local known = false
    for _, section in ipairs(M.sections) do known = known or section == args.section end
    assert(known, "Expected a section: " .. table.concat(M.sections, ", "))
    for key, value in pairs(args) do
      assert(key == "section" or key == "add" or key == "remove", "Unknown argument: " .. key)
      assert(type(value) == "string" and value:find("%S"), "Invalid " .. key)
    end
    assert(args.add or args.remove, "Expected add or remove")
    -- Read again on every call. Another task or the user may have edited it.
    local _, id, notes = current(ctx)
    assert(write(id, M.edit(notes, args.section, args.add, args.remove)))
    return { section = args.section, updated = true }
  end,
})

return M
