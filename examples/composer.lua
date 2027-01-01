local ui = require("naive.ui")

require("naive.defaults").setup {
  ---@param ctx Naive.Context
  ---@return Naive.Node?
  composer = function(ctx)
    local id = ctx.active
    if not id or not ctx.session then return nil end
    return ui.frame {
      height = 3, border = "single", padding = 2, title = ctx.session.project,
      status = "Ctrl-r add review prefix",
      ui.input {
        key = "review",
        buffer = ctx.draft,
        title = "Review",
        placeholder = "What should the agent review?",

        insert_keys = {
          ["<C-r>"] = function(text)
            naive.sessions.set_draft(id, "Review: " .. text)
          end,
        },
        ---@param text string
        on_submit = function(text)
          if text:match("%S") then naive.sessions.submit(id) end
        end,
      },
    }
  end,
}
