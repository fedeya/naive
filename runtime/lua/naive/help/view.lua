-- Read help in a picker or in a window beside the conversation.
local help = require("naive.help")
local ui = require("naive.ui")
local M = {}

local uri = "help://topics"
local place = { split = "right", collapse_below = 76, reuse = true }

local function label(topic)
  if topic.title ~= topic.tag then return topic.title end
  local summary = help.summary(topic)
  return summary ~= "" and summary or topic.signature or ""
end

---@param topic Naive.HelpTopic
---@param state {tag: string, history: string[]}
local function rows(topic, state, width)
  local topics = help.topics()
  local text, listed = help.markdown(topic, true)
  local buf = ui.buffer()
  -- Rows keep their own IDs per topic, so a jump can start at the top.
  local function line(content, item)
    item = item or {}
    item.id = item.id or topic.tag .. ":" .. #buf + 1
    return buf:line(content, item)
  end
  for i, row in ipairs(ui.markdown(text, width)) do
    table.insert(row, 1, ui.span(" "))
    line(row)
    if i == 1 then line("") end
  end
  local next_topics = #listed > 0 and listed or help.related(topic, text, topics)
  if #next_topics > 0 then
    line("")
    line({ ui.span(#listed > 0 and " Topics" or " See also", "info", true) })
    for _, item in ipairs(next_topics) do
      line({ ui.span("  " .. item.tag, "accent"), ui.span("  " .. label(item), "muted") }, { topic = item.tag })
    end
  end
  return buf
end

local function render(win)
  local state = win.state
  state.history = state.history or {}
  local topic = help.get(state.tag)[1]
  local width = math.max(10, win.width - 3)
  local key = state.tag .. ":" .. width
  if state.key ~= key then
    state.key = key
    if topic then
      state.rows = rows(topic, state, width)
    else
      state.rows = ui.buffer()
      state.rows:line(" No help for " .. state.tag)
    end
  end
  local buf = state.rows
  buf:map("q", function() naive.windows.close() end)
  buf:map("H", function()
    local previous = table.remove(state.history)
    if not previous then return end
    state.tag = previous.tag
    return previous.row
  end)
  return buf:view {
    key = "help", title = topic and topic.tag or "Help",
    on_activate = function(item)
      if not item.topic then return end
      table.insert(state.history, { tag = state.tag, row = item.id })
      state.tag = item.topic
      return item.topic .. ":1"
    end,
  }
end

naive.resources.register("help", {
  open = function() return { title = "Help", render = render } end,
  save = function(state) return state.tag end,
  restore = function(_, tag)
    return { split = place.split, collapse_below = place.collapse_below, state = { tag = tag } }
  end,
})

---@param topics? Naive.HelpTopic[]
function M.pick(topics)
  local all = topics or help.topics()
  naive.ui.select(all, {
    header = "Help", empty = "No matches", action = "open", expanded = true,
    format_item = function(topic)
      return topic.tag, label(topic)
    end,
    filter = function(items, query)
      if query:find("%S") then return help.complete(query, 100, items) end
    end,
    preview = function(topic, size) return ui.markdown(help.markdown(topic), size.width) end,
  }, function(topic)
    if topic then M.open(topic.tag) end
  end)
end

---Show a topic, reusing the help window of this session.
---@param tag string
function M.open(tag)
  local topic = help.get(tag)[1] or help.search(tag, 1)[1]
  if not topic then return naive.notify("No help for " .. tag) end
  -- Windows belong to a session. The picker preview works everywhere.
  if naive.windows.session() == 0 then return M.pick({ topic }) end
  local resource = naive.resources.get_or_create { uri = uri }
  for _, state in pairs(naive.resources.states(resource)) do
    if state.tag ~= topic.tag then
      table.insert(state.history, { tag = state.tag })
      state.tag = topic.tag
    end
  end
  local opts = { state = { tag = topic.tag } }
  for key, value in pairs(place) do opts[key] = value end
  naive.windows.open(resource, opts)
end

---@param tail string
function M.complete(tail)
  local items = {}
  for i, topic in ipairs(help.complete(tail, 50)) do
    items[i] = {
      text = "help " .. topic.tag, label = topic.tag,
      detail = label(topic),
      run = function() M.open(topic.tag) end,
    }
  end
  return items, "No matches"
end

return M
