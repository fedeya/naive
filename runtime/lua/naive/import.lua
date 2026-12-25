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
---@field stage? string Session stage that matches its state there, such as `settled`.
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

-- Seconds to wait for every source.
M.timeout = 30

local function key(backend, id) return backend .. ":" .. id end

---Shorten a title to one line.
---@param text string
function M.clean(text)
  return naive.str.truncate((text:gsub("%s+", " "):gsub("^ ", "")), 120)
end

local function text(value) return type(value) == "string" and value:find("%S") and value or nil end

-- Other programs can write anything, including JSON nulls. Keep what Naive can use.
---@return Naive.Importable?
local function normalize(item, source)
  if type(item) ~= "table" or not text(item.backend) or not text(item.id) or item.id:find("%c") then return end
  return {
    backend = item.backend, id = item.id, cwd = text(item.cwd), project = text(item.project),
    title = text(item.title), stage = text(item.stage), hidden = item.hidden == true,
    updated = type(item.updated) == "number" and item.updated or nil, source = source.name,
  }
end

---Conversations that are not in Naive yet. Settled ones come last, and each group starts with the most recent.
---@param done fun(items: Naive.Importable[], failed: string[])
function M.list(done)
  local sources, found, failed = M.sources, {}, {}
  local waiting = #sources

  local function finish()
    local known, seen, items = {}, {}, {}
    for _, name in ipairs(naive.backends.list()) do known[name] = true end
    for _, session in ipairs(naive.sessions.list()) do
      if session.native_id then seen[key(session.conversation_provider, session.native_id)] = true end
      for _, old in ipairs(session.previous_conversations or {}) do seen[key(old.provider, old.native_id)] = true end
    end
    for i, source in ipairs(sources) do
      for _, value in ipairs(found[i]) do
        local item = normalize(value, source)
        local id = item and key(item.backend, item.id)
        -- Without a directory, a later source can still describe it.
        if item and not seen[id] and (item.hidden or item.cwd) then
          seen[id] = true
          if known[item.backend] and not item.hidden then items[#items + 1] = item end
        end
      end
    end
    table.sort(items, function(a, b)
      if (a.stage == "settled") ~= (b.stage == "settled") then return b.stage == "settled" end
      if (a.updated or 0) ~= (b.updated or 0) then return (a.updated or 0) > (b.updated or 0) end
      return key(a.backend, a.id) < key(b.backend, b.id)
    end)
    done(items, failed)
  end

  local function answer(i, items, reason)
    if found[i] then return end
    if type(items) ~= "table" then items = nil end
    found[i], waiting = items or {}, waiting - 1
    -- An agent that is not installed has nothing to import.
    if not items and not tostring(reason):find("os error 2", 1, true) then failed[#failed + 1] = sources[i].name end
    if waiting == 0 then finish() end
  end

  if waiting == 0 then return finish() end
  -- One source that never answers must not hide the others.
  naive.defer(M.timeout * 1000, function()
    for i in ipairs(sources) do answer(i, nil, "timed out") end
  end)
  for i, source in ipairs(sources) do
    local ok, problem = pcall(source.list, function(items, reason) answer(i, items, reason) end)
    if not ok then answer(i, nil, problem) end
  end
end

---@param item Naive.Importable
---@param opts? {background?: boolean}
---@param done fun(session?: Naive.Session, reason?: string)
function M.attach(item, opts, done)
  local function finish(session, reason)
    if session and item.stage then
      naive.sessions.set_stage(session.id, item.stage)
      -- The callback receives a copy from before this change.
      session.stage = item.stage
    end
    done(session, reason)
  end
  local function attach(cwd, after)
    naive.sessions.create({
      cwd = cwd, project = item.project, backend = item.backend, native_id = item.id,
      title = item.title and M.clean(item.title),
      background = opts and opts.background,
    }, after)
  end
  attach(item.cwd, function(session, reason)
    -- A worktree is often gone by now. Its project can still continue the chat.
    if session or not item.project or item.project == item.cwd then return finish(session, reason) end
    attach(item.project, finish)
  end)
end

local function ago(updated)
  if not updated then return "" end
  local seconds = math.max(0, os.time() - updated)
  if seconds < 3600 then return ("%dm"):format(seconds // 60) end
  if seconds < 86400 then return ("%dh"):format(seconds // 3600) end
  return ("%dd"):format(seconds // 86400)
end

---@class Naive.ImportResult
---@field item Naive.Importable
---@field session? Naive.Session
---@field reason? string Why it was not imported.
---@field active? boolean Another program used it moments ago.

---Attach one conversation after another.
---@param items Naive.Importable[]
---@param opts? {background?: boolean}
---@param done fun(results: Naive.ImportResult[])
function M.attach_all(items, opts, done)
  local results = {}
  local function step()
    local item = items[#results + 1]
    if not item then return done(results) end
    M.attach(item, opts, function(session, reason)
      results[#results + 1] = {
        item = item, session = session, reason = reason,
        active = session and item.updated and os.time() - item.updated < M.recent or nil,
      }
      step()
    end)
  end
  step()
end

-- Toasts are narrow, so each one carries a single point.
---@param results Naive.ImportResult[]
local function report(results)
  local total, imported, active, failure = #results, 0, nil, nil
  for _, result in ipairs(results) do
    if result.session then imported = imported + 1 end
    if result.active then active = active or result.item.source end
    failure = failure or result.reason
  end
  if imported > 0 then
    naive.notify(total == 1 and "Imported from " .. results[1].item.source
      or ("Imported %d session%s"):format(imported, imported == 1 and "" or "s"))
  end
  if imported < total then
    naive.notify(total == 1 and failure or ("%d failed · %s"):format(total - imported, failure))
  end
  if active then naive.notify("Recently active · stop it in " .. active .. " first") end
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
      if item.stage then detail[#detail + 1] = item.stage end
      return item.title and M.clean(item.title) or "Untitled",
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
    M.attach_all(chosen, { background = #chosen > 1 }, report)
  end)
end

return M
