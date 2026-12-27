local ui = naive.ui

local function review_lines(root, commands, width)
  local lines = {}
  local function append(text, style)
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
    append(item.title, "info")
    append(item.template, "text")
  end
  return lines
end

---@param item Naive.CheckoutApproval
---@param done fun(index: integer)
return function(item, done)
  local root, commands, actions = item.data.root, item.data.commands, item.actions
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
        return (
          ui.dialog(ctx, {
            width = width,
            rows = 1,
            inset = true,
            hints = { { "Esc", "close" } },
            ui.text { "Resize to review commands" },
          })
        )
      end
      local lines = review_lines(root, commands, width)
      local space = ctx.height >= 20 and 1 or 0
      page = math.min(#lines, ctx.height - 8 - 4 * space)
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
        height = page + 8 + 4 * space,
        view = ui.card {
          width = width,
          pad = space,
          gap = space,
          margin = 3,
          title = { ui.span("Worktrunk · Approval", "warning", true) },
          hints = last > 0 and { { "Enter", "confirm" }, { "Ctrl-b/f", "scroll" }, { "Esc", "close" } }
            or { { "↑↓", "choose" }, { "Enter", "confirm" }, { "Esc", "close" } },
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
