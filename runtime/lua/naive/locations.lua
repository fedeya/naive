local M = {}

---@class Naive.Location
---@field session? Naive.SessionId
---@field uuid? string
---@field resource_uuid? string
---@field window? integer
---@field uri? string
---@field tab? string|false
---@field document? string
---@field position? Naive.DocumentPosition
---@field follow? boolean
---@field turn? integer
---@field label? string
---@field detail? string
---@field focus? fun(loc: Naive.Location): boolean?

---@param pos? Naive.DocumentPosition
---@return Naive.DocumentPosition?
local function copy_position(pos)
  if not pos then
    return
  end
  return { item = pos.item, line = pos.line, byte = pos.byte }
end

---@param loc Naive.Location
---@return Naive.Session?
local function resolve_session(loc)
  if loc.uuid then
    local found = naive.sessions.list({ uuid = loc.uuid })[1]
    if found then
      return found
    end
  end
  if loc.session then
    return naive.sessions.list({ id = loc.session })[1]
  end
end

---@param id Naive.SessionId
---@param tab string|false
---@return Naive.Window?
local function window_for_session(id, tab)
  local group = tab or ("workspace:" .. id)
  local first
  for _, win in ipairs(naive.windows.list()) do
    if win.group == group then
      if win.focused then
        return win
      end
      first = first or win
    end
  end
  return first
end

---@param loc Naive.Location
---@return Naive.Window?
local function resolve_window(loc)
  if loc.window then
    local win = naive.windows.get(loc.window)
    if win and (not loc.uri or win.uri == loc.uri) then
      return win
    end
  end
  if loc.uri then
    return naive.windows.find { uri = loc.uri }
  end
end

---@param session Naive.Session
---@param tab string|false
---@return string?
local function tab_label(session, tab)
  if not tab then
    return
  end
  for _, item in ipairs(naive.tabs.list(session.id)) do
    if item.key == tab then
      return item.name ~= "" and item.name or "tab"
    end
  end
end

---@param loc Naive.Location
---@return Naive.Session?
local function resolve_resource_session(loc)
  if loc.resource_uuid then
    return naive.sessions.list({ uuid = loc.resource_uuid })[1]
  end
end

---Describe a location with fresh session and window metadata.
---@param loc Naive.Location
---@param session? Naive.Session
---@param win? Naive.Window
---@return string label
---@return string? detail
function M.describe(loc, session, win)
  local conversation = require("naive.conversation")
  local projects = require("naive.projects")
  session = session or resolve_session(loc)
  local resource_session = resolve_resource_session(loc)
  win = win or resolve_window(loc)
  local title = loc.label
  local win_title
  if win and win.resource and win.resource.kind ~= "conversation" then
    local ok, resolved = pcall(naive.resources.title, win.resource)
    if ok and type(resolved) == "string" and resolved ~= "" then
      win_title = resolved
    end
  end
  if win_title and win_title ~= "" then
    title = win_title
  elseif resource_session then
    title = conversation.title(resource_session)
  elseif session then
    title = conversation.title(session)
  end
  title = title or loc.uri or "Location"

  local parts = {}
  local owner = resource_session or session
  if owner then
    if type(owner.root) == "string" then
      local label = projects.label(owner)
      if type(label) == "string" and label ~= "" then
        parts[#parts + 1] = projects.on(label, owner.host)
      end
    end
    if win_title and win_title ~= "" then
      local session_title = conversation.title(owner)
      if session_title ~= "" and session_title ~= win_title then
        parts[#parts + 1] = session_title
      end
    end
    local tab = loc.tab and session and tab_label(session, loc.tab)
    if tab and tab ~= title then
      parts[#parts + 1] = tab
    end
  end
  if loc.turn and not loc.follow then
    parts[#parts + 1] = "turn " .. loc.turn
  end
  if #parts == 0 and loc.detail then
    return title, loc.detail
  end
  return title, #parts > 0 and table.concat(parts, " · ") or nil
end

---@param opts? {session?: Naive.Session, window?: Naive.Window, doc?: table, tab?: string|false, ctx?: Naive.DocumentAction}
---@return Naive.Location?
function M.current(opts)
  opts = opts or {}
  local ctx = opts.ctx
  local session = opts.session or naive.sessions.list({ active = true })[1]
  local tab = opts.tab
  if tab == nil and session then
    tab = naive.tabs.key(session.id) or false
  end
  local win = opts.window or (ctx and ctx.window) or nil
  if not win then
    if opts.session then
      win = window_for_session(opts.session.id, tab)
    else
      win = naive.windows.current()
    end
  end

  local doc = opts.doc
  if not doc and ctx then
    local follow
    if ctx.reader and ctx.reader.follow then
      local ok, value = pcall(function()
        return ctx.reader:follow()
      end)
      if ok then
        follow = value
      end
    end
    doc = {
      key = ctx.key,
      window = ctx.window and ctx.window.id or (type(ctx.host) == "number" and ctx.host or nil),
      buffer = ctx.buffer,
      cursor = ctx.cursor,
      follow = follow,
    }
  elseif not doc then
    local focused = naive.ui.document_state()
    if focused and focused.window then
      local fwin = naive.windows.get(focused.window)
      local matches_session = not opts.session
        or (
          fwin
          and (
            fwin.group == (tab or ("workspace:" .. opts.session.id))
            or (fwin.resource and fwin.resource.session == opts.session.id)
          )
        )
      if matches_session and (not opts.window or focused.window == opts.window.id) then
        doc = focused
        if fwin then
          win = fwin
        end
      end
    end
    if not doc and win then
      doc = naive.ui.document_state(win.id)
    end
  end

  if not session and not win and not doc then
    return
  end
  local doc_window = doc and doc.window
  local win_id = doc_window or (win and win.id)
  if win_id and (not win or win.id ~= win_id) then
    win = naive.windows.get(win_id) or win
  end

  local uri = (doc and doc.buffer and doc.buffer.resource and doc.buffer.resource.uri) or (win and win.uri)
  local follow = doc and doc.follow == true or nil
  local turn
  local resource_uuid
  if win and win.resource and win.resource.kind == "conversation" then
    turn = win.cursor or win.anchor_turn
    if win.resource.session and (not session or win.resource.session ~= session.id) then
      local shown = naive.sessions.list({ id = win.resource.session })[1]
      if shown then
        resource_uuid = shown.uuid
      end
    end
  end

  ---@type Naive.Location
  local loc = {
    session = session and session.id,
    uuid = session and session.uuid,
    resource_uuid = resource_uuid,
    window = win_id,
    uri = uri,
    tab = tab,
    document = doc and doc.key,
    position = copy_position(doc and doc.cursor),
    follow = follow,
    turn = turn,
  }
  loc.label, loc.detail = M.describe(loc, session, win)
  return loc
end

---@param a? Naive.Location
---@param b? Naive.Location
---@return boolean
function M.same(a, b)
  if not a or not b then
    return false
  end
  if a.uuid and b.uuid then
    if a.uuid ~= b.uuid then
      return false
    end
  elseif a.session ~= b.session then
    return false
  end
  if a.tab ~= b.tab then
    return false
  end
  if a.uri ~= b.uri then
    return false
  end
  if a.window and b.window and a.window ~= b.window then
    return false
  end
  if a.follow ~= b.follow then
    return false
  end
  if a.position and b.position then
    return a.position.item == b.position.item and a.position.line == b.position.line
  end
  if a.turn ~= nil or b.turn ~= nil then
    return a.turn == b.turn
  end
  return true
end

---@param loc? Naive.Location
---@return boolean
function M.valid(loc)
  if type(loc) ~= "table" then
    return false
  end
  if loc.focus then
    return true
  end
  if loc.uuid or loc.session then
    if not resolve_session(loc) then
      return false
    end
    if loc.resource_uuid and not resolve_resource_session(loc) then
      return false
    end
    return true
  end
  return resolve_window(loc) ~= nil
end

local jump_token = 0

---@param loc Naive.Location
---@param target_session? Naive.Session
---@return string?
local function document_key(loc, target_session)
  if loc.document and naive.ui.document_state(loc.document) then
    return loc.document
  end
  local win = resolve_window(loc) or (target_session and window_for_session(target_session.id, loc.tab or false))
  if win then
    local state = naive.ui.document_state(win.id)
    if state and state.key then
      return state.key
    end
  end
end

---@param loc Naive.Location
---@param target_session? Naive.Session
---@return boolean done
---@return boolean retry
local function restore_document(loc, target_session)
  if not loc.position and not loc.turn and not loc.follow then
    return true, false
  end
  local key = document_key(loc, target_session)
  if not key then
    if loc.turn then
      local win = resolve_window(loc) or (target_session and window_for_session(target_session.id, loc.tab or false))
      if win and win.state and win.state.set_turn and win.state.set_turn(loc.turn) then
        return true, false
      end
    end
    return false, true
  end
  local moved = false
  local ok, stale = naive.ui.document_action(key, function(ctx)
    if loc.follow then
      ctx.reader:follow(true)
      moved = true
      return
    end
    if loc.position then
      local jumped = pcall(function()
        ctx.reader:move(loc.position, { center = true })
      end)
      if jumped then
        moved = true
        return
      end
    end
  end)
  if stale then
    return false, true
  end
  if ok and moved then
    return true, false
  end
  if loc.turn then
    local win = resolve_window(loc) or (target_session and window_for_session(target_session.id, loc.tab or false))
    if win and win.state and win.state.set_turn and win.state.set_turn(loc.turn) then
      return true, false
    end
  end
  return ok, not ok
end

---@param session_id Naive.SessionId
---@param tab string|false
---@return boolean switched
local function select_tab(session_id, tab)
  local current = naive.tabs.key(session_id) or false
  if current == tab then
    return false
  end
  for i, item in ipairs(naive.tabs.list(session_id)) do
    if (item.key or false) == tab then
      naive.tabs.select(i)
      return true
    end
  end
  return false
end

local navigating = 0

---@param fn fun(): ...
---@return ...
local function while_navigating(fn)
  navigating = navigating + 1
  local ok, result = pcall(fn)
  navigating = navigating - 1
  if not ok then
    error(result, 0)
  end
  return result
end

---Whether `naive.locations.jump` is currently restoring a saved location.
---@return boolean
function M.navigating()
  return navigating > 0
end

---Record a jump origin with the jump hook. Defaults to the current location.
---@param loc? Naive.Location
---@return boolean
function M.mark(loc)
  if navigating > 0 then
    return false
  end
  loc = loc or M.current()
  if not loc then
    return false
  end
  local event = M.jump:run({ location = loc })
  return event.cancelled ~= true
end

---Navigate to a location, restoring session, tab, window and document position.
---@param loc Naive.Location
---@return boolean
local function restore(loc)
  if not M.valid(loc) then
    return false
  end
  jump_token = jump_token + 1
  local token = jump_token

  if loc.focus then
    return while_navigating(function()
      return loc.focus(loc) ~= false
    end)
  end

  local target_session = resolve_session(loc)
  local active = naive.sessions.list({ active = true })[1]
  local switch_session = target_session ~= nil and (not active or active.id ~= target_session.id)
  if switch_session then
    naive.sessions.focus(target_session.id)
  end

  local function finish(tries)
    if token ~= jump_token then
      return
    end
    while_navigating(function()
      if target_session and loc.tab ~= nil then
        if select_tab(target_session.id, loc.tab) and tries < 20 then
          return naive.defer(16, function()
            finish(tries + 1)
          end)
        end
      end
      local win = resolve_window(loc)
      local rebind = false
      if win then
        local focused = naive.windows.current()
        if not focused or focused.id ~= win.id or not win.visible then
          naive.windows.focus(win.id)
        end
      elseif loc.window then
        local holder = naive.windows.get(loc.window)
        local shown = resolve_resource_session(loc) or target_session
        if holder and shown and holder.resource.kind == "conversation" and holder.uri ~= shown.conversation.uri then
          naive.windows.set_resource(holder.id, shown.conversation)
          naive.windows.focus(holder.id)
          rebind = true
        end
      end
      if rebind and tries < 20 then
        return naive.defer(16, function()
          finish(tries + 1)
        end)
      end
      local _, retry = restore_document(loc, target_session)
      if retry and tries < 20 then
        naive.defer(16, function()
          finish(tries + 1)
        end)
      end
    end)
  end

  if switch_session then
    naive.defer(0, function()
      finish(0)
    end)
  else
    finish(0)
  end
  return true
end

M.jump = naive.hook._callable("locations.jump", restore)

return M
