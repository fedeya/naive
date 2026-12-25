local ui = require("naive.ui")
local M = {}

local function row(key, label, selected)
  return {
    ui.span("  " .. key .. "  ", "accent", true), ui.span(label, selected and "accent" or "text", selected),
    background = selected and "selected" or nil,
  }
end

local function edit(title, initial, done)
  local value = initial or ""
  local keys = {
    ["<CR>"] = function() done(value:find("%S") and value or nil) end,
    ["<Esc>"] = function() done(initial) end,
  }
  ui.float {
    text = value, keys = { n = keys, i = keys },
    on_change = function(text) value = text end,
    render = function()
      return {
        width = 0.8, height = 3,
        view = ui.frame {
          title = " " .. title .. " ", footer = " Enter save · Esc cancel ",
          ui.field { placeholder = "Leave empty for GitHub's default" },
        },
      }
    end,
  }
end

function M.merge(pr, reviewed, submit)
  local options = { { "m", "merge", "Create a merge commit" }, { "s", "squash", "Squash and merge" },
    { "r", "rebase", "Rebase and merge" } }
  local method, title, body
  local spec
  local function send()
    if not method then return end
    ui.close()
    local payload = { sha = reviewed.headRefOid, merge_method = method }
    if method ~= "rebase" then payload.commit_title, payload.commit_message = title, body end
    submit(payload)
  end
  local keys = { q = ui.close, ["<CR>"] = send }
  for _, option in ipairs(options) do keys[option[1]] = function() method = option[2] end end
  keys.t = function()
    if method == "rebase" then return end
    edit("Commit title", title, function(value) title = value ui.float(spec) end)
  end
  keys.b = function()
    if method == "rebase" then return end
    edit("Commit message", body, function(value) body = value ui.float(spec) end)
  end
  spec = {
    mode = "normal", keys = { n = keys },
    render = function(ctx)
      local lines = {
        { ui.span("  " .. pr.repo .. " #" .. pr.number, "info", true) },
        "  " .. reviewed.headRefOid:sub(1, 12) .. " → " .. reviewed.baseRefName, "",
      }
      for _, option in ipairs(options) do
        lines[#lines + 1] = row(option[1], option[3], method == option[2])
      end
      lines[7] = ""
      if method == "rebase" then
        lines[8], lines[9] = "  Keeps individual commit messages.", ""
      else
        lines[8] = row("t", "Title    " .. (title or "GitHub default"))
        lines[9] = row("b", "Message  " .. (body or "GitHub default"))
      end
      lines[10] = ""
      lines[11] = method and row("↵", "Confirm " .. method, true) or "  Choose a merge method"
      return {
        width = math.min(64, ctx.width), height = #lines + 2,
        view = ui.frame {
          title = " Confirm merge ", footer = " Esc cancel ", style = "warning",
          ui.text(lines, { on_click = function(i)
            local option = options[i - 3]
            if option then keys[option[1]]()
            elseif i == 8 then keys.t()
            elseif i == 9 then keys.b()
            elseif i == 11 then send() end
          end }),
        },
      }
    end,
  }
  ui.float(spec)
end

function M.approve(pr, reviewed, submit)
  local function send()
    ui.close()
    submit({ event = "APPROVE", commit_id = reviewed.headRefOid })
  end
  ui.float {
    mode = "normal", keys = { n = { ["<CR>"] = send, q = ui.close } },
    render = function(ctx)
      return {
        width = math.min(60, ctx.width), height = 6,
        view = ui.frame {
          title = " Approve pull request ", footer = " Esc cancel ",
          ui.text({
            "  " .. pr.repo .. " #" .. pr.number .. " · " .. reviewed.headRefOid:sub(1, 12),
            "  " .. reviewed.title, "", row("↵", "Submit approval", true),
          }, { on_click = function(i) if i == 4 then send() end end }),
        },
      }
    end,
  }
end

function M.help()
  local lines = {
    row("j/k", "Move down/up"), row("Tab", "Toggle fold"),
    row("h/l", "Previous/next tab"), row("Enter", "Open image or toggle fold"),
    row("gd", "Diff · follow thread to code"),
    row("gc", "Comments · follow code to thread"),
    row("gs", "Checks"), row("gb", "Overview"),
    row("1–4", "Diff · fold all / files / hunks / patch"),
    row("gk", "Diff · reading order from an agent"),
    row("[k", "Previous step"), row("]k", "Next step"),
    row("[c", "Previous hunk"), row("]c", "Next hunk"), row("v", "Select rows · y copies"), "",
    row("c", "Post a comment…"), row("r", "Reply to thread…"), row("a", "Approve…"), row("m", "Merge…"),
    row("R", "Refresh"), row("q", "Close panel"), row(":review", "Action menu"),
  }
  ui.float {
    mode = "normal", keys = { n = { q = ui.close, ["?"] = ui.close } },
    render = function(ctx)
      return {
        width = math.min(48, ctx.width), height = #lines + 2,
        view = ui.frame { title = " Review keys ", footer = " Esc close ", ui.text(lines) },
      }
    end,
  }
end

return M
