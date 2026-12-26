-- Worktrunk asks for permission before creating a worktree. Its approval
-- store covers all project commands, including ones unrelated to switch.
local M = {}
local ui = naive.ui
local manual = "Run wt config approvals add in a terminal to review project commands"

local function pending(output)
  local ok, data = pcall(naive.json.decode, output)
  if not ok or type(data) ~= "table" or data.state ~= "approval_required" or type(data.commands) ~= "table" then
    return
  end
  local commands = {}
  for _, item in ipairs(data.commands) do
    if
      type(item) ~= "table"
      or type(item.approved) ~= "boolean"
      or type(item.phase) ~= "string"
      or type(item.template) ~= "string"
      or (item.name ~= nil and type(item.name) ~= "string")
    then
      return
    end
    if not item.approved then
      commands[#commands + 1] = item
    end
  end
  if #commands > 0 then
    return commands
  end
end

local function phase(item)
  return item.phase .. (item.name and " · " .. item.name or "")
end

local function review_lines(root, commands, width)
  local lines = {}
  local function append(text, style)
    -- Literal text, including multiline shell commands and Markdown punctuation.
    for _, line in ipairs(require("naive.ui.questions").lines({ approval = true }, text, width - 6)) do
      for _, span in ipairs(line) do
        span.style = style
      end
      table.insert(line, 1, ui.span("  "))
      lines[#lines + 1] = line
    end
  end
  append(root, "muted")
  for _, item in ipairs(commands) do
    lines[#lines + 1] = ""
    append(phase(item), "info")
    append(item.template, "text")
  end
  return lines
end

local actions = {
  { id = "cancel", label = "Cancel" },
  { id = "skip", label = "Skip hooks" },
  { id = "remember", label = "Approve and remember" },
}

local function details(root, commands, done)
  local selected, offset, page, last = 1, 0, 0, 0
  local function finish(index)
    if actions[index].id ~= "cancel" and (page == 0 or (actions[index].id == "remember" and offset < last)) then
      return
    end
    ui.close()
    done(index)
  end
  local function scroll(delta)
    offset = math.min(last, math.max(0, offset + delta))
  end
  local function down()
    selected = selected % #actions + 1
  end
  local function up()
    selected = (selected - 2) % #actions + 1
  end
  local spec = {
    mode = "normal",
    keys = {
      n = {
        ["<Esc>"] = ui.close,
        q = ui.close,
        ["<C-c>"] = ui.close,
        j = down,
        k = up,
        ["<Down>"] = down,
        ["<Up>"] = up,
        ["<C-f>"] = function()
          scroll(page)
        end,
        ["<C-b>"] = function()
          scroll(-page)
        end,
        ["<CR>"] = function()
          finish(selected)
        end,
      },
    },
    render = function(ctx)
      local width = math.min(ctx.width, 74)
      if width < 32 or ctx.height < 10 then
        page = 0
        return {
          width = width,
          height = 3,
          view = ui.frame { footer = " Esc close ", ui.text { " Resize to review commands" } },
        }
      end
      local lines = review_lines(root, commands, width)
      page = math.min(#lines, ctx.height - 8)
      last = #lines - page
      scroll(0)
      local buttons = {}
      for i, action in ipairs(actions) do
        local active = selected == i
        buttons[i] = {
          ui.span(active and " › " or "   ", "accent", true),
          ui.span(action.label, active and "accent" or "text", active),
          background = active and "selected" or nil,
        }
      end
      local count = #commands == 1 and "1 project command" or #commands .. " project commands"
      local hint = ""
      if offset < last then
        hint = "Scroll to review all commands"
      elseif actions[selected].id == "skip" then
        hint = width >= 42 and "Skip project and user hooks this time" or "Skip all hooks this time"
      elseif actions[selected].id == "remember" then
        hint = "Save in Worktrunk"
      end
      return {
        width = width,
        height = page + 8,
        view = ui.frame {
          title = " Worktrunk · Approval ",
          style = "warning",
          footer = last > 0 and " Ctrl-b/f scroll · Esc close " or " ↑↓ choose · Enter confirm ",
          ui.column {
            ui.text({ "  Trust " .. count .. "?" }, { height = 1 }),
            ui.text(lines, { offset = offset, height = page, on_scroll = scroll }),
            ui.rule(),
            ui.text(buttons, {
              height = 3,
              on_click = function(i)
                if actions[i] then
                  finish(i)
                end
              end,
            }),
            ui.text({ "  " .. hint }, { height = 1 }),
          },
        },
      }
    end,
  }
  ui.float(spec)
end

local function choose(session, root, commands)
  local summary = #commands == 1 and phase(commands[1]) or #commands .. " commands"
  local lines = { "Worktrunk · " .. root .. " · " .. summary }
  for _, item in ipairs(commands) do
    lines[#lines + 1] = item.template
  end
  return require("naive.checkouts").approval(session, table.concat(lines, "\n"), actions, function(answer)
    details(root, commands, answer)
  end)
end

local function preparing(session)
  local current = naive.sessions.list({ id = session.id })[1]
  return current and current.status == "preparing"
end

function M.review(argv, root, opts, report, session)
  local list = { "wt", "config", "approvals", "list", "--format=json" }
  local options = { cwd = root, env = opts.env, timeout = 10000 }
  local result = naive.system(list, options)
  local commands = not result.error and result.code == 0 and pending(result.stdout)
  if not commands or not session or session.ready then
    return nil, manual
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  report("Review Worktrunk commands")
  local choice = choose(session, root, commands)
  if choice ~= "remember" and choice ~= "skip" then
    return nil, "Worktree creation canceled"
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  if choice == "skip" then
    argv[#argv + 1] = "--no-hooks"
    return argv
  end

  -- Feed both operations the same file bytes. An edit between verification
  -- and saving cannot give approval to a command the user never saw.
  report("Checking Worktrunk commands")
  local env = {}
  for key, value in pairs(opts.env or {}) do
    env[key] = value
  end
  local path = env.WORKTRUNK_PROJECT_CONFIG_PATH or os.getenv("WORKTRUNK_PROJECT_CONFIG_PATH") or ".config/wt.toml"
  if path:sub(1, 1) ~= "/" then
    path = root .. "/" .. path
  end
  local file = naive.system({ "cat", path }, { cwd = root, binary = true, timeout = 10000 })
  if file.error or file.code ~= 0 or file.stdout == "" then
    return nil, manual
  end
  env.WORKTRUNK_PROJECT_CONFIG_PATH = "/dev/stdin"
  local snapshot = { cwd = root, env = env, stdin = file.stdout, timeout = 10000 }
  local check = naive.system(list, snapshot)
  if check.error or check.code ~= 0 then
    return nil, manual
  end
  if check.stdout ~= result.stdout then
    return nil, "Worktrunk commands changed · retry to review them"
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  local saved = naive.system({ "wt", "config", "approvals", "add", "--yes" }, snapshot)
  if saved.error or saved.code ~= 0 then
    return nil, "Could not save approvals · " .. manual
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  return argv
end

return M
