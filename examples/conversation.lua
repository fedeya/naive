-- Keep the editor above the history and approval actions below it.
local conversation = require("naive.components.conversation")
local ui = naive.ui

conversation:before("transcript", "composer")
conversation:after("composer", "project", function(ctx)
  if not ctx.owns_draft then return end
  return ui.text({ { ui.span("  " .. ctx.session.root, "muted") } }, { height = 1 })
end)
