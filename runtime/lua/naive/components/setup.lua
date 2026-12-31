local ui = require("naive.ui")

local rendered = setmetatable({}, { __mode = "k" })

---@param setup Naive.SessionSetup
---@return table[]
local function build_lines(setup)
  local title, color, detail, hint
  if setup.state == "deferred" then
    title = "This session has no working directory yet."
    color = "muted"
    hint = "Run :here to work in the project directory instead."
  elseif setup.state == "running" then
    title = ("◌ Preparing this session · %ds"):format(setup.seconds or 0)
    color = "info"
    detail = setup.step
    hint = "You can write your message meanwhile."
  else
    title = "! Could not prepare this session"
    color = "warning"
    detail = setup.error or ""
    hint = "Press Enter to try again, or run :here to work in the project directory."
  end
  local lines = { { id = "title", spans = { ui.span(title, color) } } }
  if detail then
    lines[#lines + 1] = { id = "detail", spans = { ui.span("  " .. detail:gsub("%c", " "), "text") } }
  end
  lines[#lines + 1] = { id = "blank", text = "" }
  lines[#lines + 1] = { id = "hint", spans = { ui.span(hint, "muted") } }
  return lines
end

---@param ctx Naive.ConversationContext
---@return Naive.Node
return function(ctx)
  local win, session = ctx.window, ctx.session
  local setup = session and session.setup
  if not setup then
    return win:view()
  end
  local id = session.id
  local buf = naive.buffers.get_or_create(win.resource, "naive.setup")
  local key = table.concat({
    setup.state or "",
    tostring(setup.seconds or ""),
    setup.step or "",
    setup.error or "",
  }, "\0")
  local function prepare()
    if buf.revision == 0 then
      naive.keymap.set("n", "<CR>", function()
        local current = naive.sessions.list({ id = id })[1]
        if current and current.setup and current.setup.state == "failed" then
          naive.sessions.submit(id)
        end
      end, { buffer = buf, target = "item", desc = "Retry session setup" })
    end
    if rendered[buf] == key and buf.revision > 0 then
      return
    end
    buf:replace { { id = "setup", wrap_words = true, lines = build_lines(setup) } }
    rendered[buf] = key
  end
  return win:view(ui.document {
    key = "naive.setup",
    background = "base",
    margin = 2,
    buffer = buf,
    prepare = prepare,
  })
end
