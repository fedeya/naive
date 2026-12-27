local ui = require("naive.ui")
local width = naive.str.width
local conversation = require("naive.conversation")
local waits = require("naive.components.waits")
local interrupt = require("naive.sessions").interrupt

---@param line Naive.Line
local function spans(line)
  if type(line) == "string" then return { ui.span(line) }, width(line) end
  local cells = 0
  for _, span in ipairs(line) do cells = cells + width(span.text) end
  return line, cells
end

---The session that the footer belongs to.
---@param ctx Naive.TranscriptFooterContext
local function owner(ctx)
  for _, session in ipairs(ctx.sessions or {}) do
    if session.id == ctx.session then return session end
  end
end

---@param ctx Naive.TranscriptFooterContext
---@param current boolean Shortcuts stop the current session only.
local function interrupt_label(ctx, current)
  local label = ctx.width < 40 and "stop" or "interrupt"
  if not current then return label end
  local hint = naive.keymap.hint(interrupt)
  if hint and hint:match("^Ctrl%-%a ") and ctx.width >= 40 then return hint .. " " .. label end
  hint = naive.keymap.hint("turn.interrupt")
  if ctx.vim or not hint then return label end
  if ctx.mode ~= "normal" then hint = "Esc " .. hint end
  return hint .. " " .. label
end

local paused = {}

---@param ctx Naive.TranscriptFooterContext
local function new_messages(ctx)
  if not ctx.follow then
    if ctx.window then paused[ctx.window] = nil end
    return
  end
  local seen = paused[ctx.window]
  if not seen or seen.session ~= ctx.session then
    local turn, id, bytes = ctx.latest_item("message")
    paused[ctx.window] = { session = ctx.session, turn = turn, id = id, bytes = bytes }
    return
  end
  if not seen.unread then
    local turn, id, bytes = ctx.latest_item("message")
    seen.unread = bytes and bytes > 0 and (turn ~= seen.turn or id ~= seen.id or bytes ~= seen.bytes)
  end
  if not seen.unread then return end
  local text = ctx.width >= 16 and "↓ New messages" or ctx.width >= 7 and "↓ New" or "↓"
  local space = math.max(0, (ctx.width - width(text)) // 2)
  local pad = string.rep(" ", math.min(2, space))
  local jump = ui.span(pad .. text .. pad, "transcript.new_messages")
  jump.on_click = ctx.follow
  return { ui.span(string.rep(" ", space - #pad)), jump }
end

---@param ctx Naive.TranscriptFooterContext
local function activity(ctx)
  if ctx.status ~= "sending" and ctx.status ~= "working" then return end
  local config = naive.transcript
  local spinner = not ctx.waiting and config.spinner
  local key = ctx.progress or ctx.activity
  local session = owner(ctx)
  if ctx.status == "sending" and session and conversation.switching(session) then key = "handoff" end
  local progress = config.progress[key]
  if not (spinner or progress or ctx.interrupt) then return end

  local label = ctx.interrupt and interrupt_label(ctx, not session or session.active)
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

  return line, delay
end

---@type Naive.TranscriptFooter
return function(ctx)
  local notice = new_messages(ctx)
  if ctx.height == 0 then return end
  if ctx.status == "done" and ctx.sessions and not ctx.waiting then
    local rows = waits(ctx, notice)
    if rows then return rows end
  end
  local line, delay = activity(ctx)
  if not line then
    if notice and ctx.height > 1 then return { notice } end
    return
  end
  if ctx.height < 3 then return { line }, delay end
  return { notice or "", line }, delay
end
