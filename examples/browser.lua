naive.defaults.setup()
local ui = require("naive.ui")
local workspace = ui.root()
local query = ""

---@param ctx Naive.Context
---@return Naive.Node
local function browser(ctx)
  if not ctx.session then
    return workspace(ctx)
  end
  local matches = {}
  for _, s in ipairs(ctx.sessions) do
    local text = s.project .. " " .. (s.title or s.preview or "")
    if naive.str.lower(text):find(naive.str.lower(query), 1, true) then
      matches[#matches + 1] = {
        id = tostring(s.id),
        text = { ui.span(text) },
        copy = text,
        on_activate = function()
          naive.sessions.focus(s.id)
          ui.root(workspace)
        end,
      }
    end
  end

  return ui.column {
    ui.input {
      key = "query",
      height = 1,
      title = ("Press i to search · %d matches"):format(#matches),
      initial = query,
      on_submit = function(value)
        query = value
      end,
    },
    require("naive.ui.rows").view(ctx.session.conversation, "browser", { i = { function() end } }):document(matches, {
      key = "results",
      cursorline = true,
      focus_on_click = true,
    }),
    ui.text("  Enter filter or open    Ctrl-j results    Ctrl-k search    Esc then Space b back", { height = 1 }),
  }
end

naive.keymap.set("n", "<leader>b", function()
  ui.root(ui.root() == browser and workspace or browser)
end, { desc = "session browser" })
