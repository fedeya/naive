local ui = require("naive.ui")

local function position(ctx)
  local win = ctx.window
  if ctx.owns_draft and ctx.session.active and ctx.statusline then return end
  if win.height < 4 then return end
  local label = require("naive.defaults.window_actions").position(win)
  if not label then return end
  local line = { ui.span("  " .. label, win.focused and "normal" or "muted"), background = "panel" }
  return ui.text({ line }, { height = 1, dim_with = win:key("naive.history") })
end

return ui.parts {
  { "subagents", function(ctx) return require("naive.subagents").header(ctx, ctx.window) end },
  { "position", position },
  { "transcript", function(ctx) return ctx.history { footer = naive.transcript.footer } end },
  { "queued", function(ctx) return ctx.queued() end },
  { "requests", function(ctx) return ctx.requests() end },
  { "composer", function(ctx) return ctx.composer() end },
}
