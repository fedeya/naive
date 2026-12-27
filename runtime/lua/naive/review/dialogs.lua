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
  local method, title, body, wait, fits
  local spec
  local function send()
    if not method or not fits then return end
    ui.close()
    local payload = { sha = reviewed.headRefOid, merge_method = method }
    if method ~= "rebase" then payload.commit_title, payload.commit_message = title, body end
    submit(payload, wait)
  end
  local keys = { q = ui.close, ["<CR>"] = send }
  keys.w = function() wait = not wait end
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
      lines[11] = row("w", (wait and "[x]" or "[ ]") .. " Wait for checks to pass", wait)
      lines[12] = wait and "       Keep review open while waiting" or ""
      local timing = wait and " after checks" or " now"
      lines[13] = method and row("↵", "Confirm " .. method .. timing, true) or "  Choose a merge method"
      fits = ctx.height >= #lines + 2 and ctx.width >= 39
      if not fits then
        return { width = math.min(46, ctx.width), height = 3, view = ui.frame {
          footer = " Esc cancel ", ui.text({ " Resize to review before confirming" }),
        } }
      end
      return {
        width = math.min(64, ctx.width), height = #lines + 2,
        view = ui.frame {
          title = " Confirm merge ", footer = " Esc cancel ", style = "warning",
          ui.text(lines, { on_click = function(i)
            local option = options[i - 3]
            if option then keys[option[1]]()
            elseif i == 8 then keys.t()
            elseif i == 9 then keys.b()
            elseif i == 11 then keys.w()
            elseif i == 13 then send() end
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

local function confirm(title, lines, label, send)
  local fits
  local function accept()
    if not fits then return end
    ui.close()
    send()
  end
  lines[#lines + 1] = ""
  lines[#lines + 1] = row("↵", label, true)
  ui.float {
    mode = "normal", keys = { n = { ["<CR>"] = accept, q = ui.close } },
    render = function(ctx)
      fits = ctx.height >= #lines + 2 and ctx.width >= 34
      if not fits then
        return { width = math.min(46, ctx.width), height = 3, view = ui.frame {
          footer = " Esc cancel ", ui.text({ " Resize to review before confirming" }),
        } }
      end
      return {
        width = math.min(68, ctx.width), height = #lines + 2,
        view = ui.frame {
          title = " " .. title .. " ", footer = " Esc cancel ", style = "warning",
          ui.text(lines, { on_click = function(i) if i == #lines then accept() end end }),
        },
      }
    end,
  }
end

function M.branch(pr, action, submit)
  local data = pr.data
  local lines = { "  " .. pr.repo .. " #" .. pr.number .. " · " .. data.headRefOid:sub(1, 12),
    "  " .. data.baseRefName .. " → " .. data.headRefName }
  if action == "fix" then
    lines[#lines + 1] = "  Ask this session’s agent to resolve conflicts,"
    lines[#lines + 1] = "  run checks and push to the PR branch."
    return confirm("Resolve conflicts", lines, "Send to agent", function() submit({}) end)
  end
  local method = ui.select({ "Merge", "Rebase" }, { header = "Update branch", prompt = "From " .. data.baseRefName })
  if not method then return end
  if method == "Rebase" then lines[#lines + 1] = "  Rebase rewrites branch history." end
  confirm("Update branch", lines, "Confirm " .. method:lower(), function()
    submit({ pullRequestId = data.id, expectedHeadOid = data.headRefOid, updateMethod = method:upper() })
  end)
end

function M.stack(pr, submit)
  local stack, targets = pr.stack, {}
  for i, entry in ipairs(stack.entries) do
    if entry.state ~= "OPEN" or entry.isDraft or entry.mergeable == "CONFLICTING" then break end
    targets[i] = i
  end
  if #targets == 0 then return naive.notify("Resolve conflicts or drafts at the bottom of the stack first") end
  local count = ui.select(targets, {
    header = "Merge stack #" .. stack.number .. " into " .. stack.base, prompt = "Through PR",
    format_item = function(i)
      local entry = stack.entries[i]
      return "#" .. entry.number .. " " .. entry.title:gsub("%c", " "), i .. " of " .. #stack.entries
    end,
  })
  if not count then return end
  local method = ui.select({ "merge", "squash", "rebase" }, { header = "Merge stack", prompt = "Method" })
  if not method then return end
  local lines = { "  " .. pr.repo .. " → " .. stack.base, "" }
  for i = 1, count do
    local entry = stack.entries[i]
    lines[#lines + 1] = ("  #%d  %s  %s"):format(entry.number, entry.headRefOid:sub(1, 7), entry.title:gsub("%c", " "))
  end
  confirm("Confirm stack merge", lines, ("Confirm %s · %d %s"):format(method, count, count == 1 and "PR" or "PRs"), function()
    submit({ stack = stack, count = count, method = method })
  end)
end

function M.help()
  local lines = {
    row("j/k · gj/gk", "Move by line · display row"), row("Tab", "Toggle fold"),
    row("[[ / ]]", "Previous/next tab"), row("Enter", "Open image or toggle fold"),
    row("go", "Open PR on GitHub"), row("gd", "Diff · follow thread to code"),
    row("gc", "Comments · follow code to thread"),
    row("gh", "Commits · Enter toggles patch"), row("gs", "Checks · Enter expands workflow"), row("gb", "Overview"),
    row("z1–z4", "Diff · summary / files / hunks / patch"),
    row("gK", "Diff · reading order from an agent"),
    row("[k / ]k", "Previous / next step"),
    row("[c / ]c", "Previous / next hunk"), row("v / V", "Select text / lines · y copies"), row("ih", "Patch hunk · yih copies"),
    row("c / r", "Comment / reply to thread…"), row("a / m", "Approve / merge or cancel wait"),
    row("u", "Update branch…"), row("gf", "Resolve conflicts with agent…"), row("M", "Merge native stack…"),
    row("R / q", "Refresh / close panel"), row("/ ? · n / N", "Search · next/previous match"), row(":review", "Action menu"),
  }
  ui.float {
    mode = "normal", keys = { n = { q = ui.close, ["g?"] = ui.close } },
    render = function(ctx)
      return {
        width = math.min(48, ctx.width), height = #lines + 2,
        view = ui.frame { title = " Review keys ", footer = " Esc close ", ui.text(lines) },
      }
    end,
  }
end

return M
