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
    append(item.phase .. (item.name and " · " .. item.name or ""), "info")
    append(item.template, "text")
  end
  return lines
end

local function choose(root, commands)
  return naive.task.wait(function(done)
    local choices = { "Cancel", "Continue without hooks", "Approve and remember" }
    local selected, offset, page, last = 1, 0, 0, 0
    local function finish(index)
      if index ~= 1 and (page == 0 or (index == 3 and offset < last)) then
        return
      end
      ui.close()
      done(index)
    end
    local function scroll(delta)
      offset = math.min(last, math.max(0, offset + delta))
    end
    local function down()
      selected = selected % #choices + 1
    end
    local function up()
      selected = (selected - 2) % #choices + 1
    end
    local function cancel()
      finish(1)
    end
    local spec = {
      mode = "normal",
      on_close = function()
        done(1)
      end,
      keys = {
        n = {
          ["<Esc>"] = cancel,
          q = cancel,
          ["<C-c>"] = cancel,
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
            view = ui.frame { footer = " Esc cancel ", ui.text { " Resize to review commands" } },
          }
        end
        local lines = review_lines(root, commands, width)
        page = math.min(#lines, ctx.height - 8)
        last = #lines - page
        scroll(0)
        local buttons = {}
        for i, label in ipairs(choices) do
          local active = selected == i
          buttons[i] = {
            ui.span(active and " › " or "   ", "accent", true),
            ui.span(label, active and "accent" or "text", active),
            background = active and "selected" or nil,
          }
        end
        local count = #commands == 1 and "1 project command" or #commands .. " project commands"
        local hint = ""
        if offset < last then
          hint = "Scroll to review all commands"
        elseif selected == 2 then
          hint = width >= 42 and "Skip project and user hooks this time" or "Skip all hooks this time"
        elseif selected == 3 then
          hint = "Save in Worktrunk"
        end
        return {
          width = width,
          height = page + 8,
          view = ui.frame {
            title = " Worktrunk · Approval ",
            style = "warning",
            footer = last > 0 and " Ctrl-b/f scroll · Esc cancel " or " ↑↓ choose · Enter confirm ",
            ui.column {
              ui.text({ "  Trust " .. count .. "?" }, { height = 1 }),
              ui.text(lines, { offset = offset, height = page, on_scroll = scroll }),
              ui.rule(),
              ui.text(buttons, {
                height = 3,
                on_click = function(i)
                  if choices[i] then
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
    return function()
      if ui.is_open(spec) then
        ui.close()
      end
    end
  end)
end

local function preparing(session)
  if not session or session.ready then
    return true
  end
  local current = naive.sessions.list({ id = session.id })[1]
  return current and current.status == "preparing"
end

function M.review(argv, root, opts, report, session)
  local list = { "wt", "config", "approvals", "list", "--format=json" }
  local options = { cwd = root, env = opts.env, timeout = 10000 }
  local result = naive.system(list, options)
  local commands = not result.error and result.code == 0 and pending(result.stdout)
  if not commands then
    return nil, manual
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  report("Review Worktrunk commands")
  local choice = choose(root, commands)
  if choice == 1 then
    return nil, "Worktree creation canceled"
  end
  if not preparing(session) then
    return nil, "Worktree setup stopped"
  end
  if choice == 2 then
    argv[#argv + 1] = "--no-hooks"
    return argv
  end
  if choice ~= 3 then
    return nil, "Worktree creation canceled"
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
