local epic = require("naive.epic")
local agent_panels = require("naive.agent_panels")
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
    if section ~= epic.reviews then
      notes = notes .. "\n## " .. section .. "\n"
    end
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

local function record(coordinator, owner, section, add, remove, item)
  if not epic.request(section) then
    return
  end
  if remove then
    naive.sessions.set_link(coordinator, epic.request_key(section, remove))
  end
  if add then
    local source = naive.sessions.list({ id = owner })[1]
    local turns = naive.sessions.turns(owner, { last = 1, items = 0 })
    local turn = turns and turns[1]
    local origin = {
      uuid = source.uuid,
      anchor = turn and turn.prompt and epic.anchor(turn.prompt),
      blocks = item.blocks,
      recommendation = item.recommendation,
      options = item.options,
    }
    naive.sessions.set_link(coordinator, epic.request_key(section, add), naive.json.encode(origin))
  end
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
  for _, item in ipairs(items or {}) do
    record(session, session, item.section, item.text, nil, item)
  end
  return id
end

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
    section ~= epic.questions or text:find("?", 1, true) or text:find("？", 1, true),
    "Ask one concrete question that requires the user’s decision. "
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

local blocks = {
  type = "string",
  description = "Required for a new Open questions item. Which work cannot proceed without the user's choice?",
}
local recommendation = {
  type = "string",
  description = "Required for a new Open questions item. Recommend one answer. With options, copy its exact label.",
}
local choices = {
  type = "array",
  minItems = 2,
  maxItems = 5,
  items = { type = "string" },
  description = "For Open questions only, offer two to five short replies in display order.",
}

local function validate(section, add, item)
  local options = item.options
  if not add or section ~= epic.questions then
    assert(
      options == nil and item.blocks == nil and item.recommendation == nil,
      "Only new Open questions items can have blocks, recommendation or options"
    )
    return
  end
  for _, key in ipairs { "blocks", "recommendation" } do
    local value = item[key]
    assert(
      type(value) == "string" and value:find("%S"),
      "A user decision requires "
        .. key
        .. ". Choose a safe default when possible. Keep comments in chat, progress in Plan and evidence in Reviews."
    )
    assert(not value:find("%c") and utf8.len(value) <= epic.item_chars, "Expected one short line for " .. key)
  end
  if options == nil then
    return
  end
  assert(type(options) == "table" and #options >= 2 and #options <= 5, "Expected two to five options")
  local seen, recommended = {}, false
  for i = 1, #options do
    local value = filled(options[i], "option")
    assert(not value:find("%c") and utf8.len(value) <= 60, "Expected a short option on one line")
    local key = epic.squash(value):lower()
    assert(not seen[key], "Duplicate option")
    seen[key] = true
    if value == item.recommendation then
      recommended = true
    end
  end
  assert(recommended, "The recommendation must match one option exactly")
end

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
            properties = {
              section = { type = "string", enum = epic.sections },
              text = { type = "string" },
              blocks = blocks,
              recommendation = recommendation,
              options = choices,
            },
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
        validate(item.section, item.text, item)
      end
      assert(not epic.find(naive.sessions.list(), ctx.session), "This session already belongs to an epic")
      assert(ctx.links["naive:subagent"] ~= "spawn", "A delegated task cannot start an epic")
      local id = assert(begin(ctx.session, args.title, args.items))
      naive.sessions.set_link(ctx.session, known_link, (select(2, epic.changes("", assert(read(id))))))
      agent_panels.present(ctx.session, "epic://" .. id, "epic")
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
    description = "Add or remove one item in the notes of the epic that this session works on. Pass both to replace an item. Keep Plan checkboxes through completion. Include evidence links in Reviews.",
    input_schema = {
      type = "object",
      required = { "section" },
      additionalProperties = false,
      properties = {
        section = { type = "string", enum = epic.sections },
        add = {
          type = "string",
          description = ("One sentence of at most %d characters. Use Open questions only for a choice the user must make. Supply blocks and recommendation. Keep updates in Plan and comments in chat."):format(
            epic.item_chars
          ),
        },
        blocks = blocks,
        recommendation = recommendation,
        options = choices,
        remove = { type = "string", description = "Exact text of an existing item, without its bullet." },
      },
    },
    run = function(ctx, args)
      known(args.section)
      for key, value in pairs(args) do
        if key ~= "options" and key ~= "blocks" and key ~= "recommendation" then
          assert(key == "section" or key == "add" or key == "remove", "Unknown argument: " .. key)
          filled(value, key)
        end
      end
      validate(args.section, args.add, args)
      assert(args.add or args.remove, "Expected add or remove")
      if args.add then
        brief(args.section, args.add)
      end
      local coordinator, id, notes = current(ctx)
      local edited = epic.edit(notes, args.section, args.add, args.remove)
      if edited == notes then
        return { section = args.section, updated = false }
      end
      assert(write(id, edited))
      record(coordinator.id, ctx.session, args.section, args.add, args.remove, args)
      naive.sessions.set_link(ctx.session, known_link, learned(ctx.links[known_link], notes, edited))
      if args.section == "Decisions" and args.add then
        decided[id] = true
        naive.defer(2000, announce)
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
  agent_panels.register("epic", {
    scheme = "epic",
    description = "Notes and tasks of this session's epic (opens automatically on start_epic).",
    resolve = function(ctx, target)
      assert(target == nil, "The epic panel takes no target")
      local _, id = epic.find(naive.sessions.list(), ctx.session)
      assert(id, "This session is not part of an epic")
      return "epic://" .. id
    end,
  })
  naive.instructions.add("epic", instruct)
  local group = naive.scope("epic", { clear = true })
  group:on(naive.sessions.events.signal, usage, { desc = "Count reported tokens for each epic session" })
  group:on(require("naive.github").linked, linked, { desc = "Record the first pull request linked in an epic" })
  group:hook(naive.sessions.before_submit, inform, { desc = "Give each task the notes of its epic" })
  epic.enabled.daemon = true
end

return M
