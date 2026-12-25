local ui = require("naive.ui")
local width = naive.str.width
local interrupt = require("naive.sessions").interrupt

---@param line Naive.Line
local function spans(line)
  if type(line) == "string" then return { ui.span(line) }, width(line) end
  local cells = 0
  for _, span in ipairs(line) do cells = cells + width(span.text) end
  return line, cells
end

---@param ctx Naive.TranscriptFooterContext
local function interrupt_label(ctx)
  local label = ctx.width < 40 and "stop" or "interrupt"
  local hint = naive.keymap.hint(interrupt)
  if hint and hint:match("^Ctrl%-%a ") and ctx.width >= 40 then return hint .. " " .. label end
  hint = naive.keymap.hint("turn.interrupt")
  if ctx.vim or not hint then return label end
  if ctx.mode ~= "normal" then hint = "Esc " .. hint end
  return hint .. " " .. label
end

---@type Naive.TranscriptFooter
return function(ctx)
  if ctx.height == 0 or (ctx.status ~= "sending" and ctx.status ~= "working") then return end
  local config = naive.transcript
  local spinner = not ctx.waiting and config.spinner
  local progress = config.progress[ctx.progress]
  if not (spinner or progress or ctx.interrupt) then return end

  local label = ctx.interrupt and interrupt_label(ctx)
  local room = ctx.width - 4 - (label and width(label) or 0)
  local line = { ui.span("  ") }
  local delay
  if spinner then
    local frames, interval = spinner.frames, spinner.interval
    local frame = 1 + (ctx.elapsed_ms // interval) % #frames
    local parts, cells = spans(frames[frame])
    if cells < room then
      table.move(parts, 1, #parts, #line + 1, line)
      room = room - cells
      if #frames > 1 then delay = interval - ctx.elapsed_ms % interval end
    end
  end
  if progress then
    local parts, cells = spans(progress)
    local gap = #line > 1 and 1 or 0
    if cells + gap < room then
      if gap > 0 then line[#line + 1] = ui.span(" ") end
      table.move(parts, 1, #parts, #line + 1, line)
      room = room - cells - gap
    end
  end
  if label then
    line[#line + 1] = ui.span(string.rep(" ", math.max(0, room)))
    local stop = ui.span(label, "muted")
    stop.on_click = ctx.interrupt
    line[#line + 1] = stop
  end

  -- Keep at least one history row in short splits.
  if ctx.height < 3 then return { line }, delay end
  return { "", line }, delay
end
