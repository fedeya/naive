local ui = require("naive.ui")
local conversation = require("naive.conversation")

local paste = [[
on run argv
  set png to the clipboard as «class PNGf»
  set handle to open for access POSIX file (item 1 of argv) with write permission
  try
    write png to handle
  on error msg
    close access handle
    error msg
  end try
  close access handle
end run
]]

return function(session, target, editing)
  local title = "Reply to " .. naive.str.truncate(conversation.title(session), 36)
  local suggest = require("naive.defaults.completion"):provider {
    session = session,
    sessions = naive.sessions.list(),
    cwd = session.cwd,
  }
  return require("naive.task").wait(function(done)
    local spec, text, matches, index = nil, "", {}, 1
    local function option()
      if text:match("^[1-5]$") and target.options then
        return target.options[tonumber(text)]
      end
    end
    local images = {}
    local function cleanup(keep)
      for file, dir in pairs(images) do
        if not keep or not keep:find(file, 1, true) then
          naive.fs.remove(file)
          naive.fs.remove(dir)
          images[file] = nil
        end
      end
    end
    local function close()
      cleanup()
      done(nil)
    end
    local function cancel()
      ui.close()
      close()
    end
    local function submit()
      if not text:find("%S") then
        return
      end
      ui.close()
      cleanup(text)
      done(option() or text, cleanup)
    end
    local function change(value)
      text, index = value, 1
      matches = {}
    end
    local function image()
      if naive.host.remote then
        return naive.notify("Use a path on the session host")
      end
      local dir, reason = naive.fs.tempdir(nil, "naive-epic-")
      if not dir then
        return naive.notify(reason)
      end
      local file = naive.fs.join(dir, "paste.png")
      local result = naive.system({ "/usr/bin/osascript", "-e", paste, file }, { cwd = "/", timeout = 3000 })
      if result.code ~= 0 or not ui.is_open(spec) then
        naive.fs.remove(file)
        naive.fs.remove(dir)
        if ui.is_open(spec) then
          naive.notify("No PNG on the clipboard · image paste needs macOS")
        end
        return
      end
      images[file] = dir
      spec.text = text .. (text == "" and "" or " ") .. file .. " "
      change(spec.text)
      ui.float(spec)
    end
    local function complete()
      if matches[index] then
        spec.text = matches[index].text
        change(spec.text)
        ui.float(spec)
      end
    end
    local keys = {
      ["<CR>"] = submit,
      ["<Esc>"] = cancel,
      ["<C-c>"] = cancel,
      ["<Tab>"] = complete,
      ["<C-v>"] = image,
      ["<Down>"] = function()
        if index < #matches then
          index = index + 1
        end
      end,
      ["<Up>"] = function()
        if index > 1 then
          index = index - 1
        end
      end,
    }
    spec = {
      multiline = true,
      keys = { i = keys, n = keys },
      on_change = change,
      on_close = close,
      render = function(ctx)
        local row = ui.document_row(editing.key, "gap:1")
        matches = text:find("@", 1, true) and suggest(text) or {}
        index = math.max(1, math.min(index, #matches))
        local hint = "Enter send · Esc cancel · Ctrl-N newline · Ctrl-V image"
        if option() then
          hint = "Enter send · " .. option()
        elseif matches[index] then
          hint = "Tab " .. matches[index].label .. " · " .. index .. "/" .. #matches
        elseif text == "" and target.options then
          hint = "Type a number or write a reply · Esc cancel"
        end
        local width = row and math.max(4, row.width - 7) or ctx.width
        return {
          anchor = row and "top-left" or "bottom-left",
          x = row and row.x + 5 or 0,
          y = row and row.y or 0,
          width = width,
          height = 3,
          view = ui.row {
            ui.text(
              { { ui.span("│", "accent") }, { ui.span("│", "accent") }, { ui.span("│", "muted") } },
              { width = 2 }
            ),
            ui.column {
              ui.field { placeholder = title .. "…", height = 2 },
              ui.text({ { ui.span(naive.str.truncate(hint, math.max(1, width - 2)), "muted") } }, { height = 1 }),
            },
          },
        }
      end,
    }
    ui.float(spec)
    return function()
      cleanup()
      if ui.is_open(spec) then
        ui.close()
      end
    end
  end)
end
