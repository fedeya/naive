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

function M.new_session()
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
      return projects.scratch()
    end
    -- Custom checkouts decide when to prepare the directory.
    naive.sessions.create({
      cwd = project.path, prepare = checkouts.create ~= checkouts.directory,
    })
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
    local open, settled = organize.split(sessions)
    for _, session in ipairs(settled) do open[#open + 1] = session end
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

---@param title string
---@param prompt string
---@param skip boolean
---@param submit fun(text?: string)
local function write_answer(title, prompt, skip, submit)
  local ui = naive.ui
  local text, offset = "", 0
  local function scroll(step) offset = math.max(0, offset + step) end
  local keys = {
    ["<Esc>"] = ui.close, ["<C-c>"] = ui.close,
    ["<C-b>"] = function() scroll(-3) end,
    ["<C-f>"] = function() scroll(3) end,
    ["<CR>"] = function()
      if not text:find("%S") then return end
      ui.close()
      submit(text)
    end,
  }
  if skip then
    keys["<C-s>"] = function()
      ui.close()
      submit()
    end
  end
  ui.float {
    keys = { i = keys, n = keys },
    on_change = function(value) text = value end,
    render = function(ctx)
      local width = math.max(3, math.min(72, ctx.width - 2))
      local lines = ui.markdown(prompt, math.max(1, width - 4))
      local page = math.max(1, math.min(#lines, ctx.height - 6))
      local overflow = math.max(0, #lines - page)
      offset = math.min(offset, overflow)
      local footer = { ui.span(" Enter ", "text"), ui.span("answer ", "muted") }
      if skip and width >= 30 then
        footer[#footer + 1] = ui.span(" Ctrl-s ", "text")
        footer[#footer + 1] = ui.span("skip ", "muted")
      end
      if width >= (skip and 42 or 28) then
        footer[#footer + 1] = ui.span(" Esc ", "text")
        footer[#footer + 1] = ui.span("close ", "muted")
      end
      return {
        width = width, height = page + 4,
        view = ui.frame {
          ui.column {
            ui.row {
              ui.text("", { width = 1 }),
              ui.text(lines, { offset = offset, on_scroll = scroll }),
              ui.text("", { width = 1 }),
            },
            ui.rule(),
            ui.row {
              ui.text({ { ui.span(" ❯ ", "accent", true) } }, { width = 3 }),
              ui.field { placeholder = "Type your answer…" },
              height = 1,
            },
          },
          title = " " .. title .. " ", style = "accent", footer = footer,
          status = overflow > 0 and (width >= 40 and " Ctrl-b/f scroll " or " ^B/F ") or nil,
        },
      }
    end,
  }
end

---@param item Naive.Request
---@param write? boolean
function M.question(item, write)
  local data = type(item.data) == "table" and item.data or {}
  local header = data.index and data.total and ("Question %s of %s"):format(data.index, data.total)
  local prompt = item.title
  if item.description ~= "" then prompt = prompt .. "\n\n" .. item.description end

  local function answer(id, text)
    naive.requests.respond(item, id, text)
    if not data.next_request then return end

    -- Follow only the expected continuation, never an unrelated request or another session.
    local session = naive.windows.session()
    local stop
    stop = naive.on("session.request", function(event)
      if event.session.id ~= session or event.request_id ~= data.next_request then return end
      stop()
      local active = current()
      if naive.ui.is_open() or not active or active.id ~= session then return end
      for _, next_item in ipairs(active.requests or {}) do
        if next_item.id == event.request_id and next_item.turn == item.turn and next_item.kind == "question" then
          return M.question(next_item)
        end
      end
    end)
    -- A cancellation or failed dispatch may leave no next question.
    naive.defer(1500, stop)
  end

  local has_text, skip, choices = false, false, false
  for _, action in ipairs(item.actions) do
    if action.id == data.text_action then has_text = true
    elseif action.id == "decline" then skip = true
    else choices = true end
  end
  local function input()
    write_answer(header or "Your answer", prompt, skip, function(text)
      answer(text and data.text_action or "decline", text)
    end)
  end
  if has_text and (write or not choices) then return input() end

  header = header or "Choose an answer"
  naive.ui.select(item.actions, {
    header = header, prompt = header, action = "answer", expanded = true,
    format_item = function(action) return action.label, action.detail end,
    preview = function(action, size)
      local text = prompt
      if naive.str.width(action.label) > size.width then text = text .. "\n\n" .. action.label end
      if action.detail then text = text .. "\n\n" .. action.detail end
      return text
    end,
    -- Keep the full question scrollable even on short, narrow screens.
    layout = function(ctx, bounds)
      if not bounds.preview and ctx.height >= 11 then
        bounds.height = ctx.height
        bounds.preview = "below"
        bounds.preview_size = math.max(4, ctx.height // 2 - 1)
      end
      return bounds
    end,
  }, function(action)
    if not action then return end
    if action.id == data.text_action then return input() end
    answer(action.id)
  end)
end

function M.requests()
  local pending, questions = {}, false
  for _, item in ipairs(naive.requests.list()) do
    if not item.responding then
      pending[#pending + 1] = item
      if item.kind == "question" then questions = true end
    end
  end
  if #pending == 0 then return naive.notify("No pending requests") end
  if questions and #pending == 1 then return M.question(pending[1]) end

  -- A question occupies one row even if it has many possible answers.
  local choices = {}
  for _, item in ipairs(pending) do
    if item.kind == "question" then
      choices[#choices + 1] = { request = item }
    else
      for _, action in ipairs(item.actions) do
        choices[#choices + 1] = { request = item, action = action }
      end
    end
  end
  naive.ui.select(choices, {
    header = "Pending requests", prompt = "Choose a response", action = questions and "select" or "respond",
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
    if not choice.action then return M.question(choice.request) end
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
function M.agent()
  local session = current()
  if not session then return naive.notify("Open a session first") end
  if session.busy then return naive.notify("Wait for the current turn to finish before switching agents") end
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
