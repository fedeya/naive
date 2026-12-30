local checkouts = require("naive.checkouts")
local projects = require("naive.projects")
local conversation = require("naive.conversation")
local editor = require("naive.editor")
local organize = require("naive.sessions")
local turns = require("naive.turns")

---@class Naive.Pickers
---@field session_order? fun(a: Naive.Session, b: Naive.Session): boolean
local M = {}

---@param path string
---@param host? string
---@return string
local function short(path, host)
  local home = not host and os.getenv("HOME")
  if home and home ~= "" and (path == home or path:sub(1, #home + 1) == home .. "/") then
    return "~" .. path:sub(#home + 1)
  end
  return path
end

---@param host? string
local function standalone(host) return { name = "No project", path = "", host = host, standalone = true } end

---@param source fun(done: fun(items: Naive.Project[]))
---@param opts Naive.SelectOptions<Naive.Project>
---@param choose fun(item: Naive.Project)
---@param hosts (string|false)[] Where a typed path can be.
local function directories(source, opts, choose, hosts)
  opts.preset, opts.placeholder = "dropdown", "Name or path…"
  opts.empty = "No matches. Try ~/ or an absolute path."
  opts.format_item = function(item)
    local name = projects.on(item.name, item.host)
    if item.standalone then return name, "New empty directory" end
    return name, short(item.path, item.host), item.open
  end
  opts.filter = function(_, query)
    if not query:match("^[~.]") and not query:find("/", 1, true) then return end
    local typed = {}
    for _, host in ipairs(hosts) do
      typed[#typed + 1] = { name = query:match("([^/]+)/?$") or query, path = query, host = host or nil }
    end
    return typed
  end
  opts.keep_open = true
  naive.ui.select(source, opts, function(item)
    if item then choose(item) end
  end)
end

function M.projects()
  local items = projects.recent()
  if #items == 0 then return naive.notify("No open projects · use :new") end
  naive.ui.select(items, {
    preset = "dropdown", prompt = "Switch project", action = "switch", search_detail = true,
    placeholder = "Search open projects…", empty = "No matching project. Use :new to start one.",
    format_item = function(session)
      return projects.on(session.project, session.host), short(session.root, session.host), session.active
    end,
    to_location = function(session) return { session = session.id, uuid = session.uuid } end,
  }, function(session)
    if session then naive.sessions.focus(session.id) end
  end)
end

---Whether new sessions get a directory of their own. The computer that runs them decides.
---@param host? string
---@return boolean? prepare, string? reason
local function prepares(host)
  if not host and not naive.host.remote then return checkouts.create ~= checkouts.directory end
  return naive.bridge.call("checkouts.prepares", nil, nil, { host = host })
end

---@param backend? string
---@param options? table<string, string>
---@param path? string
---@param host? string|false Offer the projects of one computer. Without it, a chosen agent or option means the primary.
function M.new_session(backend, options, path, host)
  local asking = false
  local function create(cwd, on)
    if asking then return end
    asking = true
    local prepare, reason = prepares(on or nil)
    asking = false
    if prepare == nil then
      return naive.notify("Cannot start a session on " .. (on or "the other computer") .. " · " .. tostring(reason))
    end
    naive.sessions.create({ cwd = cwd, host = on or nil, backend = backend, options = options, prepare = prepare })
  end
  if path then return create(path, host) end
  if host == nil then host = type(backend) ~= "string" and not (type(options) == "table" and next(options)) end
  local hosts = projects.hosts(host)
  directories(function(done)
    naive.projects.list(function(items)
      for i, name in ipairs(hosts) do
        table.insert(items, i == 1 and math.min(2, #items + 1) or #items + 1, standalone(name or nil))
      end
      done(items)
    end, { host = host })
  end, {
    header = "New session", prompt = "Choose project", action = "create",
  }, function(project)
    if project.standalone then
      naive.ui.close()
      return projects.scratch(backend, options, project.host or false)
    end
    create(project.path, project.host)
  end, hosts)
end

local function open_hit(hit)
  naive.sessions.focus(hit.session)
  turns.reveal(hit.session, hit.uuid, hit.turn_uuid)
end

function M.search()
  local current = naive.sessions.list({ active = true })[1]
  local query, generation, publish = "", 0, nil
  local opts = {
    preset = "dropdown", prompt = "Saved turns", action = "open",
    placeholder = "Search prompts and replies…", expanded = true, search_detail = true,
    empty = "Type to search local history.",
    format_item = function(hit) return hit.label, hit.snippet end,
    to_location = function(hit)
      return {
        session = hit.session,
        uuid = hit.uuid,
        label = hit.label,
        text = hit.snippet,
        focus = function()
          open_hit(hit)
          return true
        end,
      }
    end,
  }
  local function search()
    local request = generation
    naive.sessions.search(query, { limit = 100 }, function(page, reason)
      if request ~= generation then return end
      local rows, labels = {}, {}
      for _, hit in ipairs(page and page.matches or {}) do
        if hit.session then
          local label = labels[hit.session]
          if not label then
            local s = naive.sessions.list({ id = hit.session })[1]
            if s and s.uuid == hit.uuid then
              label = conversation.title(s)
              if not current or s.root ~= current.root then label = label .. " · " .. s.project end
              labels[hit.session] = label
            end
          end
          if label then
            hit.label = label
            hit.snippet = hit.snippet:gsub("%s+", " ")
            rows[#rows + 1] = hit
          end
        end
      end
      opts.empty = reason or "No matching turns."
      publish(rows)
    end)
  end
  opts.filter = function(items, text)
    if query == text then return items end
    query, generation = text, generation + 1
    naive.cancel_timer(search)
    if text:find("%S") then
      opts.empty = "Searching…"
      naive.defer(100, search)
    else
      opts.empty = "Type to search local history."
    end
    return {}
  end
  naive.ui.select(function(done)
    publish = done
    done({})
  end, opts, function(hit)
    generation = generation + 1
    naive.cancel_timer(search)
    if hit then open_hit(hit) end
  end)
end

function M.sessions()
  local sessions = naive.sessions.list()
  if #sessions == 0 then return naive.notify("No sessions yet") end
  M.choose_session(sessions, "Sessions")
end

---@param session Naive.Session
local function session_row(session)
  return conversation.title(session),
    projects.on(projects.label(session), session.host) .. (session.stage == "settled" and " · settled" or "")
      .. (session.active and " · current" or ""),
    conversation.icon(session)
end

---@param sessions Naive.Session[]
local function ordered_sessions(sessions)
  if M.session_order then
    table.sort(sessions, M.session_order)
    return sessions
  end
  return organize.ordered(sessions)
end

---Switch across pending requests, sessions and available projects in one picker.
function M.smart()
  local sessions = ordered_sessions(naive.sessions.list())
  local open = {}
  for _, session in ipairs(sessions) do
    if session.stage ~= "settled" then
      open[(session.host or "") .. "\0" .. session.root] = true
    end
  end
  local function build(listed)
    local items = {}
    for _, session in ipairs(sessions) do
      items[#items + 1] = { session = session }
    end
    for _, project in ipairs(listed or {}) do
      if not open[(project.host or "") .. "\0" .. project.path] then
        items[#items + 1] = { project = project }
      end
    end
    return items
  end

  naive.ui.select(function(done)
    naive.projects.list(function(listed)
      done(build(listed))
    end)
  end, {
    prompt = "Switch", action = "open", expanded = true,
    placeholder = "Search sessions or projects…", empty = "No matching sessions or projects.",
    search_detail = true,
    format_item = function(item)
      if item.session then return session_row(item.session) end
      local project = item.project
      return projects.on(project.name, project.host), short(project.path, project.host) .. " · project"
    end,
    preview = function(item, size)
      if item.session then return conversation.preview(item.session, size) end
      local project = item.project
      return projects.on(project.name, project.host) .. "\n\n" .. short(project.path, project.host)
        .. "\n\nStart a new session in this project."
    end,
    preview_end = true,
    on_move = function(item) naive.sessions.prefetch(item.session and item.session.id or nil) end,
    on_empty = function() naive.sessions.prefetch(nil) end,
    to_location = function(item)
      if item.session then return { session = item.session.id, uuid = item.session.uuid } end
      local project = item.project
      return {
        uri = "project://" .. project.path,
        focus = function()
          M.new_session(nil, nil, project.path, project.host)
          return true
        end,
      }
    end,
  }, function(item)
    if not item then return end
    if item.session then return naive.sessions.focus(item.session.id) end
    M.new_session(nil, nil, item.project.path, item.project.host)
  end)
end

---@param sessions Naive.Session[]
---@param header string
function M.choose_session(sessions, header)
  sessions = ordered_sessions(sessions)

  naive.ui.select(sessions, {
    prompt = header, action = "open", expanded = true,
    placeholder = "Search by title or project…", empty = "No matching sessions.",
    search_detail = true,
    format_item = session_row,
    preview = conversation.preview,
    preview_end = true,
    on_move = function(session) naive.sessions.prefetch(session.id) end,
    on_empty = function() naive.sessions.prefetch(nil) end,
    to_location = function(session) return { session = session.id, uuid = session.uuid } end,
  }, function(session)
    if session then naive.sessions.focus(session.id) end
  end)
end

function M.shell(cwd)
  naive.terminals.open({ cwd = cwd })
end

---@param cwd? string
function M.editor(cwd)
  editor.project(cwd)
end

function M.open()
  local live = naive.terminals.list()
  if #live == 0 then return naive.notify("No running terminals") end
  local current = naive.terminals.current()
  naive.ui.select(live, {
    preset = "dropdown", prompt = "Running terminals", action = "resume", search_detail = true,
    placeholder = "Search by program or path…", empty = "No matching terminals.",
    format_item = function(term)
      local program = editor.shared(term) and "nvim" or term.process or term.command[1] or "shell"
      local name = term.cwd:match("([^/]+)$") or term.cwd
      return projects.on(name .. " · " .. program .. " #" .. term.id, term.host), short(term.cwd, term.host),
        current and current.id == term.id
    end,
    to_location = function(term)
      return {
        uri = term.resource.uri,
        focus = function()
          naive.terminals.open({ resource = term.resource })
          return true
        end,
      }
    end,
  }, function(term)
    if term then naive.terminals.open({ resource = term.resource }) end
  end)
end

---@return Naive.Session?
local function current()
  return naive.sessions.list({ active = true })[1]
end

local questions_ui = require("naive.ui.questions")

function M.requests()
  local setup = checkouts.pending(current())
  if setup then return setup.open() end
  local pending, dialogs = {}, false
  for _, item in ipairs(naive.requests.list()) do
    if not item.responding then
      pending[#pending + 1] = item
      if questions_ui.handles(item) then dialogs = true end
    end
  end
  if #pending == 0 then return naive.notify("No pending requests") end
  if dialogs and #pending == 1 then return questions_ui.open(pending[1]) end

  local choices = {}
  for _, item in ipairs(pending) do
    if questions_ui.handles(item) then
      choices[#choices + 1] = { request = item }
    else
      for _, action in ipairs(item.actions) do
        choices[#choices + 1] = { request = item, action = action }
      end
    end
  end
  naive.ui.select(choices, {
    preset = "wide", header = "Pending requests", prompt = "Choose a response", action = dialogs and "select" or "respond",
    format_item = function(choice)
      local item = choice.request
      if not choice.action then return item.title, item.description end
      return choice.action.label .. " · " .. item.title, choice.action.detail or item.description
    end,
    preview = function(choice)
      local item = choice.request
      return item.title .. "\n\n" .. item.description
    end,
    to_location = function(choice)
      local item = choice.request
      if choice.action and item.actions and item.actions[1] ~= choice.action then return end
      local session = naive.sessions.list({ id = item.session })[1]
      return {
        session = item.session,
        uuid = session and session.uuid,
        label = item.title,
        text = item.description,
      }
    end,
  }, function(choice)
    if not choice then return end
    if not choice.action then return questions_ui.open(choice.request) end
    naive.requests.respond(choice.request, choice.action.id)
  end)
end

---@param option Naive.SessionOption
local function choose_value(option)
  naive.ui.select(option.choices, {
    preset = "select", header = option.name, prompt = "Applies to this session", action = "select",
    start_on_marked = true,
    format_item = function(choice)
      return choice.label, choice.detail, choice.id == option.value
    end,
  }, function(choice)
    if choice then naive.sessions.set_option(option.id, choice.id) end
  end)
end

---Choose who answers the next prompt.
function M.agent(backend, options)
  local session = current()
  if not session then return naive.notify("Open a session first") end
  if session.busy then return naive.notify("Wait for the current turn to finish before switching agents") end
  if backend then return naive.sessions.set_backend(backend, options) end
  naive.ui.select(naive.backends.list(session.host), {
    preset = "select", header = "Agent", prompt = session.saved and "Share recent chat on next send" or "Answers this session", action = "select",
    start_on_marked = true,
    format_item = function(name)
      return conversation.agent(name), nil, name == session.provider
    end,
  }, function(name)
    if name and (current() or {}).id == session.id then naive.sessions.set_backend(name) end
  end)
end

---Choose a value for one option, or an option first when it is omitted.
---@param id? string
function M.options(id)
  if not naive.projects.current() then return naive.notify("Open a session first") end
  local options = naive.sessions.options()
  if #options == 0 then return naive.notify("The agent has not listed its options yet") end
  if id then
    for _, option in ipairs(options) do
      if option.id == id then return choose_value(option) end
    end
    return naive.notify("Not available for this session · " .. id)
  end
  naive.ui.select(options, {
    preset = "select", header = "Agent", prompt = "Change an option", action = "choose",
    format_item = function(option) return option.name, option.label end,
  }, function(option)
    if option then choose_value(option) end
  end)
end

return M
