-- Keep the notes of each epic, give them to its tasks and register the tools
-- that agents use.
local epic = require("naive.epic")
local conversation = require("naive.conversation")
local github = require("naive.github")
local link, known_link = epic.links.notes, epic.links.known
local tokens_link, started_link, first_link = epic.links.tokens, epic.links.started, epic.links.first_pr

---@param text string
---@param role "coordinator"|"task"
---@param cwd string
---@return string
local function guide(text, role, cwd)
  for _, tool in ipairs(naive.tools.list(cwd)) do
    if tool.name == "watch_pull_request" then
      return text .. "\n\n" .. epic.watch[role]
    end
  end
  return text
end

-- Notes ------------------------------------------------------------------

---@param id string
---@return string?
local function read(id)
  return (naive.fs.read(epic.path(id)))
end

---@param id string
---@param text string
---@return boolean? written
---@return string? reason
local function write(id, text)
  local made, reason = naive.fs.mkdir(epic.directory, { mode = "700" })
  if not made then
    return nil, reason
  end
  return naive.fs.write(epic.path(id), text)
end

---@param title string
---@param items? {section: string, text: string}[]
---@return string? id
---@return string? reason
local function create(title, items)
  local heading = naive.str.truncate(epic.squash(title), 64)
  local notes = "# " .. heading .. "\n"
  if heading ~= epic.squash(title) then
    notes = notes .. "\n" .. title .. "\n"
  end
  for _, section in ipairs(epic.sections) do
    notes = notes .. "\n## " .. section .. "\n"
  end
  for _, item in ipairs(items or {}) do
    notes = epic.edit(notes, item.section, item.text)
  end
  local id = ("%s-%06x"):format(os.date("%Y%m%d-%H%M%S"), math.random(0, 0xffffff))
  local saved, reason = write(id, notes)
  if saved then
    return id
  end
  return nil, reason
end

---Write the first notes and make a session their coordinator.
---@param session Naive.SessionId
---@param title string
---@param items? {section: string, text: string}[]
---@return string? id
---@return string? reason
local function begin(session, title, items)
  local id, reason = create(title, items)
  if not id then
    return nil, reason
  end
  naive.sessions.set_link(session, link, id)
  naive.sessions.set_link(session, started_link, tostring(os.time()))
  return id
end

-- A session knows what it writes itself.
---@param known? string
---@param before string
---@param after string
---@return string
local function learned(known, before, after)
  if not known then
    return (select(2, epic.changes("", after)))
  end
  local old, new = {}, {}
  for _, piece in ipairs(epic.pieces(before)) do
    old[piece.id] = true
  end
  for _, piece in ipairs(epic.pieces(after)) do
    new[piece.id] = true
  end
  -- `seen:` has no comma after it, so the pattern skips it.
  known = known:gsub("(%x+),", function(id)
    return old[id] and not new[id] and "" or nil
  end)
  for id in pairs(new) do
    if not old[id] then
      known = known .. id .. ","
    end
  end
  return known
end

-- Agents -----------------------------------------------------------------

-- Only count usage reported while the session belongs to this epic.
local function usage(event)
  local data, session = event.data, event.session
  if data.kind ~= "token_usage" or type(data.tokens) ~= "number" or data.tokens <= 0 then
    return
  end
  if not session.links[link] and not (epic.delegated(session) and epic.find(naive.sessions.list(), session.id)) then
    return
  end
  local total = (tonumber(session.links[tokens_link]) or 0) + data.tokens
  naive.sessions.set_link(session.id, tokens_link, tostring(total))
end

local function linked(event)
  local coordinator = epic.find(naive.sessions.list(), event.session_id)
  if coordinator and coordinator.links[started_link] and not coordinator.links[first_link] then
    naive.sessions.set_link(coordinator.id, first_link, tostring(os.time()))
  end
end

---@param ctx Naive.AgentContext
---@return string?
local function instruct(ctx)
  if ctx.links[link] then
    return ctx.tools.update_epic and guide(epic.coordinator, "coordinator", ctx.cwd) .. "\n\n" .. epic.staffing()
  end
  if ctx.tools.start_epic and ctx.links["naive:subagent"] ~= "spawn" then
    return epic.offer
  end
end

---@param text string
---@return string
local function shortened(text)
  if #text <= epic.context_bytes then
    return text
  end
  return text:sub(1, utf8.offset(text, 0, epic.context_bytes + 1) - 1)
    .. "\n[… truncated, call read_epic with full=true …]"
end

-- A task starts without its parent's conversation, so its first prompt has the
-- notes. Later prompts of the coordinator and its tasks have what changed.
---@param event Naive.SubmitEvent
local function inform(event)
  local session = event.session
  if event.cancelled or not (epic.delegated(session) or session.links[link]) then
    return
  end
  local _, id = epic.find(naive.sessions.list(), session.id)
  local notes = id and read(id)
  if not notes then
    return
  end
  local known, context = session.links[known_link], nil
  local changes, now = epic.changes(known or "", notes)
  if epic.delegated(session) and not session.saved then
    context = guide(epic.task, "task", session.cwd)
      .. "\n\nThe notes at the start, for reference:\n> "
      .. shortened(notes):gsub("\n*$", ""):gsub("\n", "\n> ")
  elseif known and changes then
    context = "The notes of this epic changed since you last saw them:\n" .. shortened(changes)
  end
  if now ~= known then
    naive.sessions.set_link(session.id, known_link, now)
  end
  if context then
    event.context = event.context and event.context .. "\n\n" .. context or context
  end
end

-- A decision can change what a running task should do, so do not wait for its
-- next turn. Several changes in a row arrive together.
local decided = {}
local function announce()
  local epics, sessions = decided, naive.sessions.list { writable = true }
  decided = {}
  for _, coordinator in ipairs(sessions) do
    local id = coordinator.links[link]
    local notes = id and epics[id] and read(id)
    for _, task in ipairs(notes and epic.tasks(sessions, coordinator.id) or {}) do
      local session = task.session
      local known = session.links[known_link]
      local changes, now = epic.changes(known or "", notes, "Decisions")
      if known and changes and session.busy and session.steerable and session.links["naive:report"] == "pending" then
        local sent = pcall(require("naive.delegation").send, { session = coordinator.id }, {
          session_id = session.uuid,
          message = "The decisions of this epic changed. Check whether they affect your task, and continue.\n"
            .. shortened(changes),
        })
        -- Otherwise its next prompt has them.
        if sent then
          naive.sessions.set_link(session.id, known_link, now)
        end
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
  local coordinator, id = epic.find(sessions, ctx.session)
  assert(coordinator and id, "This session is not part of an epic")
  return coordinator, id, assert(read(id), "The notes of this epic are missing"), sessions
end

---@param section any
---@return string
local function known(section)
  for _, name in ipairs(epic.sections) do
    if name == section then
      return name
    end
  end
  error("Expected a section: " .. table.concat(epic.sections, ", "))
end

-- Agents tend to file reports and leftover work as notes. Refuse what does not
-- fit in a glance and say where it belongs.
---@param section string
---@param text string
---@return string
local function brief(section, text)
  local size = utf8.len(epic.squash(text)) or #text
  assert(
    size <= epic.item_chars,
    (
      "This item has %d characters and the limit is %d. Write one sentence with the outcome. "
      .. "Results and details stay in the task, its pull request or a document."
    ):format(size, epic.item_chars)
  )
  assert(
    section ~= epic.questions or text:find("[?？]"),
    "Open questions only takes a question for the user. "
      .. "Work that is left goes in Plan, and what you can settle yourself in Decisions."
  )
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
      type = "object",
      required = { "title" },
      additionalProperties = false,
      properties = {
        title = { type = "string", description = "The outcome in a few words." },
        items = {
          type = "array",
          description = ("What this conversation already settled and what remains. One sentence of at most %d characters each."):format(
            epic.item_chars
          ),
          items = {
            type = "object",
            required = { "section", "text" },
            additionalProperties = false,
            properties = { section = { type = "string", enum = epic.sections }, text = { type = "string" } },
          },
        },
      },
    },
    run = function(ctx, args)
      for key in pairs(args) do
        assert(key == "title" or key == "items", "Unknown argument: " .. key)
      end
      filled(args.title, "title")
      assert(args.items == nil or type(args.items) == "table", "Invalid items")
      for _, item in ipairs(args.items or {}) do
        assert(type(item) == "table", "Invalid items")
        known(item.section)
        brief(item.section, filled(item.text, "text"))
      end
      assert(not epic.find(naive.sessions.list(), ctx.session), "This session already belongs to an epic")
      assert(ctx.links["naive:subagent"] ~= "spawn", "A delegated task cannot start an epic")
      local id = assert(begin(ctx.session, args.title, args.items))
      naive.sessions.set_link(ctx.session, known_link, (select(2, epic.changes("", assert(read(id))))))
      -- A running conversation only gets new instructions when it restarts.
      return {
        notes = read(id),
        instructions = guide(epic.coordinator, "coordinator", ctx.cwd) .. "\n\n" .. epic.staffing(),
        next = "Tell the user what you noted and which tasks you propose. Wait for their answer before you delegate.",
      }
    end,
  })

  add("read_epic", {
    description = "Read open tasks and unseen note changes. Use full=true to recover all notes and find past owners.",
    input_schema = {
      type = "object",
      additionalProperties = false,
      properties = { full = { type = "boolean" } },
    },
    run = function(ctx, args)
      for key, value in pairs(args) do
        assert(key == "full" and type(value) == "boolean", "Expected full boolean")
      end
      local coordinator, _, notes, sessions = current(ctx)
      local rows = naive.json.decode("[]")
      local tasks = epic.tasks(sessions, coordinator.id)
      for _, task in ipairs(tasks) do
        if args.full or epic.unfinished(task) then
          local pulls, chosen = github.label(task.session), epic.model(task.session)
          rows[#rows + 1] = {
            session_id = task.session.uuid,
            title = conversation.title(task.session),
            agent = task.session.provider,
            model = chosen and chosen.value or nil,
            state = task.state,
            pull_requests = pulls ~= "" and pulls or nil,
          }
        end
      end
      local seen = ctx.links[known_link]
      local changes, now = epic.changes(seen or "", notes)
      if seen ~= now then
        naive.sessions.set_link(ctx.session, known_link, now)
      end
      local full_notes = args.full or not seen
      return {
        tasks = rows,
        omitted = #tasks - #rows,
        notes = full_notes and notes or nil,
        changes = not full_notes and changes or nil,
        staffing = args.full and coordinator.id == ctx.session and epic.staffing() or nil,
      }
    end,
  })

  add("update_epic", {
    description = "Add or remove one item in the notes of the epic that this session works on. Pass both to replace an item.",
    input_schema = {
      type = "object",
      required = { "section" },
      additionalProperties = false,
      properties = {
        section = { type = "string", enum = epic.sections },
        add = {
          type = "string",
          description = ("One sentence of at most %d characters. Include the reason for a decision and your recommendation for a question."):format(
            epic.item_chars
          ),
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
      if args.add then
        brief(args.section, args.add)
      end
      -- Read again on every call. Another task or the user may have edited it.
      local _, id, notes = current(ctx)
      local edited = epic.edit(notes, args.section, args.add, args.remove)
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

local bridge = naive.bridge
local M = {}

---@param opts? table
function M.setup(opts)
  epic.configure(opts)
  register()
  if epic.enabled.daemon then
    return
  end
  -- The client only knows the ID. The notes can be on another computer.
  bridge.handle("epic.notes", function(id)
    local text = read(id)
    if not text then
      return nil, "Notes not found · " .. epic.path(id)
    end
    return { text = text, path = epic.path(id) }
  end)
  bridge.handle("epic.create", function(args)
    local session = naive.sessions.list({ uuid = args.session })[1]
    if not session then
      return nil, "Unknown session"
    end
    return begin(session.id, args.title)
  end)
  naive.instructions.add("epic", instruct)
  local group = naive.group("epic", { clear = true })
  group:on("session.signal", usage, { desc = "Count reported tokens for each epic session" })
  group:on("github.link", linked, { desc = "Record the first pull request linked in an epic" })
  group:on("session.before_submit", inform, { desc = "Give each task the notes of its epic" })
  epic.enabled.daemon = true
end

return M
