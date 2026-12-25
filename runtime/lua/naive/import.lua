-- Continue conversations that started in another program. Naive keeps only a
-- reference to them, and the agent still owns the messages.
local ui = require("naive.ui")
local conversation = require("naive.conversation")

local M = {}

---@class Naive.Importable
---@field backend string Registered backend that can continue it.
---@field id string Native conversation ID of that backend.
---@field cwd? string Where the agent ran.
---@field project? string Project directory, when it ran in a worktree.
---@field title? string
---@field updated? number Unix seconds of the last activity.
---@field hidden? boolean Leave it out, even if a later source lists it too.
---@field source? string Set by `list`.

---@class Naive.Importer
---@field name string
---@field list fun(done: fun(items?: Naive.Importable[], reason?: string)) Call done once.

-- The first source that lists a conversation describes it.
---@type Naive.Importer[]
M.sources = {
  require("naive.importers.t3code"),
  require("naive.importers.codex"),
  require("naive.importers.claude"),
  -- Without the parentheses, the loader path that require also returns would count.
  (require("naive.importers.opencode")),
}

-- Seconds since the last activity while another program may still be writing.
M.recent = 600

local function key(backend, id) return backend .. ":" .. id end

local function clean(text)
  return naive.str.truncate((text:gsub("%s+", " "):gsub("^ ", "")), 120)
end

---Conversations that are not in Naive yet, most recent first.
---@param done fun(items: Naive.Importable[], failed: string[])
function M.list(done)
  local sources, found, failed = M.sources, {}, {}
  local waiting = #sources

  local function finish()
    local known, seen, items = {}, {}, {}
    for _, name in ipairs(naive.backends.list()) do known[name] = true end
    for _, session in ipairs(naive.sessions.list()) do
      if session.native_id then seen[key(session.conversation_provider, session.native_id)] = true end
    end
    for i, source in ipairs(sources) do
      for _, item in ipairs(found[i]) do
        local id = key(item.backend, item.id)
        if not seen[id] then
          seen[id] = true
          if known[item.backend] and not item.hidden and type(item.cwd) == "string" then
            item.source = source.name
            if type(item.title) ~= "string" or not item.title:find("%S") then item.title = nil end
            items[#items + 1] = item
          end
        end
      end
    end
    table.sort(items, function(a, b)
      if (a.updated or 0) ~= (b.updated or 0) then return (a.updated or 0) > (b.updated or 0) end
      return key(a.backend, a.id) < key(b.backend, b.id)
    end)
    done(items, failed)
  end

  if waiting == 0 then return finish() end
  for i, source in ipairs(sources) do
    source.list(function(items, reason)
      if found[i] then return end
      found[i], waiting = items or {}, waiting - 1
      -- An agent that is not installed has nothing to import.
      if not items and not (reason or ""):find("os error 2", 1, true) then failed[#failed + 1] = source.name end
      if waiting == 0 then finish() end
    end)
  end
end

---@param item Naive.Importable
---@param opts? {background?: boolean}
---@param done fun(session?: Naive.Session, reason?: string)
function M.attach(item, opts, done)
  local function attach(cwd, finish)
    naive.sessions.create({
      cwd = cwd, project = item.project, backend = item.backend, native_id = item.id,
      title = item.title and clean(item.title),
      background = opts and opts.background,
    }, finish)
  end
  attach(item.cwd, function(session, reason)
    -- A worktree is often gone by now. Its project can still continue the chat.
    if session or not item.project or item.project == item.cwd then return done(session, reason) end
    attach(item.project, done)
  end)
end

local function ago(updated)
  if not updated then return "" end
  local seconds = math.max(0, os.time() - updated)
  if seconds < 3600 then return ("%dm"):format(seconds // 60) end
  if seconds < 86400 then return ("%dh"):format(seconds // 3600) end
  return ("%dd"):format(seconds // 86400)
end

---@param items Naive.Importable[]
local function import(items)
  local total, imported, active, failure = #items, 0, nil, nil
  -- Toasts are narrow, so each one carries a single point.
  local function report()
    if imported > 0 then
      naive.notify(total == 1 and "Imported from " .. items[1].source
        or ("Imported %d session%s"):format(imported, imported == 1 and "" or "s"))
    end
    if imported < total then
      naive.notify(total == 1 and failure or ("%d failed · %s"):format(total - imported, failure))
    end
    if active then naive.notify("Recently active · stop it in " .. active .. " first") end
  end
  local function step(index)
    local item = items[index]
    if not item then return report() end
    M.attach(item, { background = total > 1 }, function(session, reason)
      if session then
        imported = imported + 1
        if item.updated and os.time() - item.updated < M.recent then active = active or item.source end
      else
        failure = failure or reason
      end
      step(index + 1)
    end)
  end
  step(1)
end

---Choose what to import. Several marked conversations stay in the background.
function M.pick()
  local marked, icons = {}, {}
  local function toggle(item)
    marked[item] = not marked[item] or nil
    -- The picker keeps this span for as long as the row exists.
    icons[item].text = marked[item] and "●" or " "
  end
  naive.ui.select(function(done)
    M.list(function(items, failed)
      done(items)
      if #failed > 0 then naive.notify("Could not list sessions from " .. table.concat(failed, ", ")) end
    end)
  end, {
    header = "Import", prompt = "Continue a session from another program", action = "import",
    placeholder = "Search by title, project or program…", empty = "Nothing to import.",
    expanded = true, search_detail = true, keep_open = true,
    actions = { { key = "<C-x>", desc = "mark", run = toggle } },
    format_item = function(item)
      icons[item] = icons[item] or ui.span(" ", "info")
      local agent = conversation.agent(item.backend)
      local source = (item.source == agent or item.source:find(agent, 1, true) == 1) and item.source
        or item.source .. " · " .. agent
      local path = item.project or item.cwd
      local detail = { source, path:match("([^/]+)/?$") or path }
      if item.updated then detail[#detail + 1] = ago(item.updated) end
      return item.title and clean(item.title) or "Untitled",
        table.concat(detail, " · "), icons[item]
    end,
  }, function(item)
    if not item then return end
    local chosen = {}
    for other in pairs(marked) do chosen[#chosen + 1] = other end
    if #chosen == 0 then chosen[1] = item end
    -- The last one created leads the sidebar, so finish with the most recent.
    table.sort(chosen, function(a, b) return (a.updated or 0) < (b.updated or 0) end)
    naive.ui.close()
    import(chosen)
  end)
end

return M
