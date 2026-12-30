local ui = require("naive.ui")
local active, slots = {}, {}
local limit = 3
local frames = { "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }
local marks = {
  info = ui.span(" • ", "info"),
  success = ui.span(" ✓ ", "accent"),
  error = ui.span(" ! ", "warning", true),
}

local Toast = {}
Toast.__index = Toast

local function remove(self)
  for i, toast in ipairs(active) do
    if toast == self then table.remove(active, i) return end
  end
end

function Toast:close()
  if self.closed then return end
  self.closed = true
  if self.expire then naive.cancel_timer(self.expire) end
  self.expire = nil
  remove(self)
  ui.redraw()
  if #slots > #active then table.remove(slots)() end
end

local arm = ui.loader(function(_, item)
  local toast = item.toast
  if toast.closed or toast.expire or toast.version ~= item.version then return end
  local function expire()
    if toast.expire == expire then toast:close() end
  end
  toast.expire = expire
  naive.defer(toast.duration, expire)
end)

local function render(ctx, index)
  if ctx.dialog or ctx.keys or ctx.width < 24 or ctx.height < 7 then return end
  local toast = active[index]
  if not toast then return end
  local function rows(item) return math.max(1, ui.cells(item.height, ctx.height)) end
  local y = 1
  for i = 1, index - 1 do y = y + rows(active[i]) + 1 end
  local height = math.min(rows(toast), ctx.height - y - 2)
  if height < 1 then return end
  local width = math.min(math.max(1, ui.cells(toast.width, ctx.width)), ctx.width - 6)
  local content = toast.content
  if type(content) == "string" then
    width = math.min(width, 48)
    local line = content:gsub("%c", " ")
    content = height > 1 and ui.text(line, { wrap = true }) or ui.text(naive.str.truncate(line, width))
  end
  local mark, delay = marks[toast.kind], nil
  if toast.kind == "loading" then
    local frame = frames[1 + (ctx.elapsed_ms // 90) % #frames]
    mark = ui.span(" " .. frame .. " ", "info")
    delay = 90 - ctx.elapsed_ms % 90
  end
  if toast.duration > 0 and not toast.expire then
    arm(index, { toast = toast, version = toast.version })
  end
  return {
    anchor = "top-right", x = 1, y = y, width = width + 4, height = height, background = "popover",
    view = ui.row { ui.text({ { mark } }, { width = 3 }), content, ui.text("", { width = 1 }) },
  }, delay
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
    local cells = naive.str.width(content)
    width = math.max(1, math.min(48, cells))
    height = kind == "error" and cells > width and 3 or 1
  else
    width, height = content.width or 32, content.height or 1
    local body = {}
    for key, value in pairs(content) do
      if key ~= "width" and key ~= "height" then body[key] = value end
    end
    content = body
  end
  width, height = opts.width or width, opts.height or height
  assert(width > 0 and height > 0, "Invalid toast size")
  ui.cells(width, 1)
  ui.cells(height, 1)
  naive.after_action(function()
    if self.closed then return end
    self.kind, self.content = kind, content
    self.width, self.height = width, height
    if self.expire then naive.cancel_timer(self.expire) end
    self.version = (self.version or 0) + 1
    self.duration, self.expire = duration, nil
    remove(self)
    table.insert(active, 1, self)
    ui.redraw()
    if #slots < math.min(limit, #active) then
      local index = #slots + 1
      slots[index] = ui.float {
        focusable = false,
        render = function(ctx) return render(ctx, index) end,
      }
    end
  end)
end

function naive.notify(content, opts)
  local toast = setmetatable({}, Toast)
  toast:update(content, opts)
  return toast
end

local function label(session)
  return session.title or session.project or ("Session " .. session.id)
end

local scope = naive.scope("notifications", { clear = true, role = "client" })
scope:on(naive.sessions.events.idle, function(event)
  if not event.announce then return end
  local session = event.session
  local message = "Agent finished"
  if not session.active then
    message = message .. " · " .. require("naive.projects").on(label(session), session.host)
  end
  naive.notify(message, { kind = "success" })
end, { desc = "Show agents that finished" })

scope:on(naive.terminals.notification, function(event)
  if event.terminal.focused then return end
  local parts = {}
  for _, text in ipairs({ event.title, event.body }) do
    if text ~= "" then parts[#parts + 1] = text end
  end
  if #parts > 0 then naive.notify(table.concat(parts, " · ")) end
end, { desc = "Show notifications from terminal programs" })

if naive.role == "client" then
  local transport = naive.scope()
  ---@type table<string|false, table<string|integer, table>> The primary is false.
  local shown = {}
  ---@param host? string
  local function toasts(host)
    local key = host or false
    shown[key] = shown[key] or {}
    return shown[key]
  end
  ---@param host? string
  local function from(content, host)
    return host and type(content) == "string" and host .. " · " .. content or content
  end
  ---@param host? string
  local function dismiss(host)
    for _, toast in pairs(toasts(host)) do
      if toast.duration == 0 then toast:close() end
    end
    shown[host or false] = nil
  end
  transport:watch(naive.bridge.connected, function(connected)
    if not connected then dismiss() end
  end)
  transport:watch(naive.hosts.connections, function(current, previous)
    for name in pairs(previous) do
      if not current[name] then dismiss(name) end
    end
  end)
  local notices = naive.bridge.shared("naive.notify.active", function(id, notice, host)
    local list = toasts(host)
    local toast = list[id]
    if notice then
      local content = from(notice.content, host)
      if toast and not toast.closed then return toast:update(content, notice.opts) end
      list[id] = naive.notify(content, notice.opts)
    elseif toast then
      toast:close()
      list[id] = nil
    end
  end)
  transport:defer(notices.dispose)
  transport:defer(naive.bridge.on("naive.notify", function(notice, host)
    local list = toasts(host)
    for id, toast in pairs(list) do
      if toast.closed then list[id] = nil end
    end
    local content = from(notice.content, host)
    if not notice.close and not notice.update then
      list[notice.id] = naive.notify(content, notice.opts)
      return
    end
    local toast = list[notice.id]
    if not toast then return end
    if notice.update then return toast:update(content, notice.opts) end
    list[notice.id] = nil
    toast:close()
  end, { host = true }))
  transport:defer(function()
    for key in pairs(shown) do dismiss(key or nil) end
  end)
end

return {
  render = render,
  latest = function() return active[1] and active[1].content end,
}
