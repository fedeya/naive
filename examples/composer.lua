-- Run with: naive --config examples/composer.lua
local ui = require("naive.ui")

require("naive.defaults").setup {
  composer = function(ctx)
    local id = ctx.active
    if not id then return nil end
    return ui.input {
      key = "review",
      buffer = ctx.draft,
      title = "Review",
      height = 3,
      border = true,
      label = ctx.session.project,
      placeholder = "What should the agent review?",
      hint = "Ctrl-r add review prefix",
      insert_keys = {
        ["<C-r>"] = function(text)
          naive.sessions.set_draft(id, "Review: " .. text)
        end,
      },
      submit_label = "send",
      on_submit = function(text)
        if text:match("%S") then naive.sessions.submit(id) end
      end,
    }
  end,
}
