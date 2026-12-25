local checkouts = require("naive.checkouts")
local projects = require("naive.projects")
local conversation = require("naive.conversation")
local organize = require("naive.sessions")

---@class Naive.Pickers
---@field session_order? fun(a: Naive.Session, b: Naive.Session): boolean
local M = {}

-- A path opens a directory outside the list. Anything else matches by name.
---@param query string
---@return Naive.Project[]?
local function typed_path(_, query)
  if query:match("^[~.]") or query:find("/", 1, true) then
    local name = query:match("([^/]+)/?$") or query
    return { { name = name, path = query } }
  end
end

---@param path string
---@return string
local function short(path)
  local home = os.getenv("HOME")
  if home and home ~= "" and (path == home or path:sub(1, #home + 1) == home .. "/") then
    return "~" .. path:sub(#home + 1)
  end
  return path
end

local standalone = { name = "No project", path = "" }

---@param source fun(done: fun(items: Naive.Project[]))
---@param opts Naive.SelectOptions<Naive.Project>
---@param choose fun(item: Naive.Project)
local function directories(source, opts, choose)
  opts.placeholder = "Name or path…"
  opts.empty = "No matches. Try ~/ or an absolute path."
  opts.format_item = function(item)
    if item == standalone then return item.name, "New empty directory" end
    return item.name, short(item.path), item.open
  end
  opts.filter = typed_path
  opts.keep_open = true
  naive.ui.select(source, opts, function(item)
    if item then choose(item) end
  end)
end

function M.projects()
  directories(naive.projects.list, {
    header = "Projects", prompt = "Open project", action = "open",
  }, function(project)
    naive.projects.open(project.path)
  end)
end

function M.new_session(backend, options, path)
  local function create(cwd)
    -- Custom checkouts decide when to prepare the directory.
    naive.sessions.create({
      cwd = cwd, backend = backend, options = options, prepare = checkouts.create ~= checkouts.directory,
    })
  end
  if path then return create(path) end
  directories(function(done)
    naive.projects.list(function(items)
      -- Keep Enter on the first project when one is available.
      table.insert(items, math.min(2, #items + 1), standalone)
      done(items)
    end)
  end, {
    header = "New session", prompt = "Choose project", action = "create",
  }, function(project)
    if project == standalone then
      naive.ui.close()
      return projects.scratch(backend, options)
    end
    create(project.path)
  end)
end

function M.sessions()
  local sessions = naive.sessions.list()
  if #sessions == 0 then return naive.notify("No sessions yet") end
  M.choose_session(sessions, "Sessions")
end

---@param sessions Naive.Session[]
---@param header string
function M.choose_session(sessions, header)
  if M.session_order then
    table.sort(sessions, M.session_order)
  else
    local open, settled, done = organize.split(sessions)
    table.move(settled, 1, #settled, #open + 1, open)
    table.move(done, 1, #done, #open + 1, open)
    sessions = open
  end

  naive.ui.select(sessions, {
    prompt = header, action = "open", expanded = true,
    placeholder = "Search by title or project…", empty = "No matching sessions.",
    search_detail = true,
    format_item = function(session)
      return conversation.title(session),
        projects.label(session) .. (session.stage == "settled" and " · settled" or "")
          .. (session.active and " · current" or ""),
        conversation.icon(session)
    end,
    preview = conversation.preview,
    preview_end = true,
    on_move = function(session) naive.sessions.prefetch(session.id) end,
    on_empty = function() naive.sessions.prefetch(nil) end,
  }, function(session)
    if session then naive.sessions.focus(session.id) end
  end)
end

function M.shell(cwd)
  naive.terminals.open({ cwd = cwd })
end

---@param cwd? string
function M.editor(cwd)
  naive.terminals.open({ cwd = cwd, command = { "nvim", "." } })
end

function M.open()
  local live = naive.terminals.list()
  directories(function(done)
    ---@param projects Naive.Project[]
    naive.projects.list(function(projects)
      ---@type Naive.Project[], table<string, boolean>
      local entries, editors = {}, {}
      for _, term in ipairs(live) do
        local program = term.command[1] or "shell"
        if program == "nvim" and term.command[2] == "." and #term.command == 2 then
          editors[term.cwd] = true
        end
        local name = term.cwd:match("([^/]+)$") or term.cwd
        entries[#entries + 1] = {
          name = name .. " · " .. program .. " #" .. term.id, path = term.cwd, open = true, terminal = term,
        }
      end
      for _, project in ipairs(projects) do
        if not editors[project.path] then
          entries[#entries + 1] = { name = project.name, path = project.path }
        end
      end
      done(entries)
    end)
  end, {
    header = "Terminals", prompt = "Resume terminal or open in Neovim", action = "open",
  }, function(item)
    if item.terminal then
      naive.terminals.open(item.terminal)
    else
      M.editor(item.path)
    end
  end)
end

---@return Naive.Session?
local function current()
  for _, session in ipairs(naive.sessions.list()) do
    if session.active then return session end
  end
end

local questions_ui = require("naive.ui.questions")

function M.requests()
  local pending, dialogs = {}, false
  for _, item in ipairs(naive.requests.list()) do
    if not item.responding then
      pending[#pending + 1] = item
      if questions_ui.handles(item) then dialogs = true end
    end
  end
  if #pending == 0 then return naive.notify("No pending requests") end
  if dialogs and #pending == 1 then return questions_ui.open(pending[1]) end

  -- Keep all answers to a question or permission request together.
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
    header = "Pending requests", prompt = "Choose a response", action = dialogs and "select" or "respond",
    format_item = function(choice)
      local item = choice.request
      if not choice.action then return item.title, item.description end
      return choice.action.label .. " · " .. item.title, choice.action.detail or item.description
    end,
    preview = function(choice)
      local item = choice.request
      return item.title .. "\n\n" .. item.description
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
    header = option.name, prompt = "Applies to this session", action = "select",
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
  naive.ui.select(naive.backends.list(), {
    header = "Agent", prompt = session.saved and "Share recent chat on next send" or "Answers this session", action = "select",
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
    header = "Agent", prompt = "Change an option", action = "choose",
    format_item = function(option) return option.name, option.label end,
  }, function(option)
    if option then choose_value(option) end
  end)
end

return M
