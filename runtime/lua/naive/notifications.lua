local ui = require("naive.ui")
local active = {}
local frames = { "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }
local marks = {
  info = ui.span(" • ", "info"),
  success = ui.span(" ✓ ", "accent"),
  error = ui.span(" ! ", "warning", true),
}

local Toast = {}
Toast.__index = Toast

function Toast:close()
  if self.closed then return end
  self.closed = true
  self.expire = nil
  for i, toast in ipairs(active) do
    if toast == self then table.remove(active, i) return end
  end
end

function Toast:update(content, opts)
  if self.closed then return end
  opts = opts or {}
  local kind = opts.kind or "info"
  assert(marks[kind] or kind == "loading", "Unknown toast kind")
  local duration = opts.duration or (kind == "loading" and 0 or 3500)
  assert(math.type(duration) == "integer" and duration >= 0 and duration <= 0xffffffff, "Invalid toast duration")
  assert(type(content) == "string" or (type(content) == "table" and content.kind),
    "Expected text or a UI node")
  local width, height
  if type(content) == "string" then
    content = content:gsub("%c", " ")
    width, height = math.max(1, naive.str.width(content)), 1
  else
    width, height = content.width or 32, content.height or 1
  end
  width, height = opts.width or width, opts.height or height
  assert(math.type(width) == "integer" and width > 0 and math.type(height) == "integer" and height > 0,
    "Invalid toast size")
  self.kind, self.content = kind, content
  self.width, self.height = width, height
  -- Reusing the callback resets its timer. Invalidate it when switching to persistent content.
  if duration == 0 then
    self.expire = nil
  else
    if not self.expire then
      local function expire()
        if self.expire == expire then self:close() end
      end
      self.expire = expire
    end
    naive.defer(duration, self.expire)
  end
end

function ui.toast(content, opts)
  local toast = setmetatable({}, Toast)
  toast:update(content, opts)
  table.insert(active, toast)
  return toast
end

function ui.overlays(ctx)
  if #active == 0 or ctx.width < 24 or ctx.height < 7 then return end
  local views, delay = {}, nil
  local y = 1
  for i = #active, math.max(1, #active - 2), -1 do
    local toast = active[i]
    local height = math.min(toast.height, ctx.height - y - 2)
    if height < 1 then break end
    local width = math.min(toast.width, ctx.width - 6)
    local content = toast.content
    if type(content) == "string" then
      width = math.min(width, 48)
      content = ui.text(naive.str.truncate(content, width))
    end
    local mark = marks[toast.kind]
    if toast.kind == "loading" then
      local frame = frames[1 + (ctx.elapsed_ms // 90) % #frames]
      mark = ui.span(" " .. frame .. " ", "info")
      delay = 90 - ctx.elapsed_ms % 90
    end
    views[#views + 1] = {
      x = ctx.width - width - 5, y = y, width = width + 4, height = height,
      view = ui.row { ui.text({ { mark } }, { width = 3 }), content, ui.text("", { width = 1 }) },
    }
    y = y + height + 1
  end
  return views, delay
end

naive.group("notifications", { clear = true }):on("session.finish", function(event)
  if event.outcome ~= "completed" then return end
  local session = event.session
  local message = "Agent finished"
  if not session.active then
    message = message .. " · " .. (session.title or session.project or ("Session " .. session.id))
  end
  ui.toast(message, { kind = "success" })
end, { desc = "Show completed agent turns" })
