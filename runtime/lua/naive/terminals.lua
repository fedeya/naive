local projects = require("naive.projects")
local editor = require("naive.editor")
local conversation = require("naive.conversation")
local M = {}

local function walk(node, placement, visit)
  if node.kind == "window" then
    if node.resource then
      visit(node.resource, placement)
    end
    return
  end
  for index, child in ipairs(node.children) do
    local kind = placement
    if node.kind == "split" or (node.kind == "overlay" and index == 2) then
      kind = node.kind
    end
    walk(child, kind, visit)
  end
end

local function mounted(live, id, locations, session)
  local tree = naive.tabs.tree(id)
  if not tree or not tree.root then
    return 0
  end
  local seen, count = {}, 0
  for index, tab in ipairs(tree.root.children) do
    walk(tab, nil, function(resource, placement)
      if not live[resource] then
        return
      end
      if not seen[resource] then
        seen[resource] = true
        count = count + 1
      end
      if locations then
        local label = tab.label and tab.label ~= "" and " (" .. tab.label .. ")" or ""
        local place = "tab " .. index .. label
        if placement then
          place = (index == 1 and label == "" and "" or place .. " · ") .. placement
        end
        local text = (session and conversation.title(session) or "Home") .. " · " .. place
        local prior = locations[resource]
        locations[resource] = prior and prior .. " / " .. text or text
      end
    end)
  end
  return count
end

local function resources(terms)
  local live = {}
  for _, term in ipairs(terms) do
    live[term.resource] = true
  end
  return live
end

function M.counts(ctx)
  local counts = {}
  if not ctx.terminals or #ctx.terminals == 0 then
    return counts
  end
  local live = resources(ctx.terminals)
  for _, session in ipairs(ctx.sessions) do
    counts[session.id] = mounted(live, session.id)
  end
  return counts
end

function M.locations(terms)
  local live, locations = resources(terms), {}
  for _, session in ipairs(naive.sessions.list()) do
    mounted(live, session.id, locations, session)
  end
  mounted(live, 0, locations)
  return locations
end

local function rows(terms)
  local locations = M.locations(terms)
  local items, names = {}, {}
  for _, term in ipairs(terms) do
    local command = term.command[1]
    local program = editor.shared(term) and "nvim" or term.process or (command and command:match("[^/]+$")) or "shell"
    local label = projects.on(program, term.host and "@" .. term.host)
    local location = locations[term.resource] or "detached"
    local detail = location .. " · " .. projects.short(term.cwd, term.host)
    local key = label .. "\0" .. detail
    names[key] = (names[key] or 0) + 1
    items[#items + 1] = { term = term, label = label, detail = detail, key = key }
  end
  for _, item in ipairs(items) do
    if names[item.key] > 1 then
      item.label = item.label .. " #" .. item.term.id
    end
  end
  return items
end

local function preview(item, size)
  local term = item.term
  local lines = {}
  local function muted(text)
    lines[#lines + 1] = { naive.ui.span(naive.str.truncate(text, size.width), "muted") }
  end
  if (#term.command > 1 or (term.command[1] and term.command[1] ~= item.label)) and size.height >= 5 then
    muted((table.concat(term.command, " "):gsub("%c", " ")))
  end
  if size.height >= 4 then
    muted(item.detail)
    lines[#lines + 1] = {}
  end
  local text = naive.terminals.text(term.resource, { lines = math.max(1, size.height - #lines) })
  if not text or text == "" then
    muted(text and "No output yet." or "Screen unavailable.")
  else
    for line in (text .. "\n"):gmatch("(.-)\n") do
      lines[#lines + 1] = { naive.ui.span(line, "text") }
    end
  end
  return lines
end

function M.pick()
  local terms = naive.terminals.list()
  if #terms == 0 then
    return naive.notify("No running terminals")
  end
  local current = naive.terminals.current()
  local reload
  local items = rows(terms)
  local function close(item)
    naive.terminals.close(item.term.resource)
    local remaining = {}
    for _, row in ipairs(items) do
      if row ~= item then
        remaining[#remaining + 1] = row
      end
    end
    if #remaining == 0 then
      return naive.ui.close()
    end
    items = remaining
    reload(items)
  end
  naive.ui.select(function(done)
    reload = done
    done(items)
  end, {
    preset = "wide",
    prompt = "Terminals",
    action = "open",
    search_detail = true,
    placeholder = "Search by program, session, location or path…",
    empty = "No matching terminals.",
    keep_open = true,
    preview_end = true,
    preview = preview,
    actions = { { key = "<C-x>", desc = "kill", run = close } },
    format_item = function(item)
      return item.label, item.detail, current and current.id == item.term.id
    end,
  }, function(item)
    if item then
      naive.ui.close()
      naive.terminals.open { resource = item.term.resource }
    end
  end)
end

return M
