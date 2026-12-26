-- Build each window independently. The editor and permissions follow the draft.
local ui = naive.ui

local function header(ctx)
  local title = ctx.owns_draft and "Conversation" or "Reading"
  return ui.text({ {
    ui.span("  " .. title .. "  ", "accent", true),
    ui.span(ctx.session.project, "muted"),
    background = "panel",
  } }, { height = 1 })
end

-- Preserve message order and fold the work between consecutive messages.
local function turn(source)
  local blocks = { ui.item(source.prompt) }
  local work = {}
  local function flush()
    if #work == 0 then return end
    blocks[#blocks + 1] = ui.fold {
      key = "work-" .. work[1].source.id,
      summary = ("Agent activity (%d)"):format(#work),
      children = work,
    }
    work = {}
  end
  for _, item in ipairs(source.items) do
    if item.kind == "thinking" or item.kind == "command" or item.kind == "tool" then
      work[#work + 1] = ui.item(item)
    else
      flush()
      blocks[#blocks + 1] = ui.item(item)
    end
  end
  flush()
  return blocks
end

local function activity(live)
  local label = live.waiting and "Waiting for approval" or "Working"
  local line = { ui.span("  " .. label, "info") }
  if live.interrupt then
    local stop = ui.span("   Stop", "muted")
    stop.on_click = live.interrupt
    line[#line + 1] = stop
  end
  return { line }
end

require("naive.defaults").setup {
  conversation = function(ctx)
    return ui.column {
      header(ctx),
      ctx.owns_draft and ctx.session.busy and ctx.activity { render = activity } or nil,
      ctx.history { render = ctx.owns_draft and turn or naive.transcript.views.full },
      ctx.queued(),
      ctx.requests(),
      ctx.composer(),
    }
  end,
}
