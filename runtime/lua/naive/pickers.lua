---@class Naive.Pickers
local M = {}

---@param items Naive.Project[]
---@param query string
---@return Naive.Project[]
local function directory_filter(items, query)
  if query:match("^[~.]") or query:find("/", 1, true) then
    local name = query:match("([^/]+)/?$") or query
    return { { name = name, path = query } }
  end
  local matches, needle = {}, naive.str.lower(query)
  for _, item in ipairs(items) do
    if naive.str.lower(item.name):find(needle, 1, true) then
      matches[#matches + 1] = item
    end
  end
  return matches
end

---@param source fun(done: fun(items: Naive.Project[]))
---@param opts Naive.SelectOptions<Naive.Project>
---@param choose fun(item: Naive.Project)
local function directories(source, opts, choose)
  opts.placeholder = "Name or path…"
  opts.empty = "No matches. Try ~/ or an absolute path."
  opts.format_item = function(item) return item.name, item.path, item.open end
  opts.filter = directory_filter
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

function M.new_session()
  directories(naive.projects.list, {
    header = "New session", prompt = "Choose project", action = "create",
  }, function(project)
    naive.sessions.create({ cwd = project.path })
  end)
end

function M.shell()
  naive.terminals.open()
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
          name = name .. " · " .. program, path = term.cwd, open = true, terminal = term,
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

function M.requests()
  ---@type {request: Naive.Request, action: Naive.RequestAction}[]
  local choices = {}
  for _, item in ipairs(naive.requests.list()) do
    if not item.responding then
      for _, action in ipairs(item.actions) do
        choices[#choices + 1] = { request = item, action = action }
      end
    end
  end
  if #choices == 0 then return naive.notify("No pending requests") end
  naive.ui.select(choices, {
    header = "Pending requests", prompt = "Choose a response", action = "respond",
    format_item = function(choice)
      local item = choice.request
      return choice.action.label .. " · " .. item.title, item.description
    end,
  }, function(choice)
    if choice then naive.requests.respond(choice.request, choice.action.id) end
  end)
end

return M
