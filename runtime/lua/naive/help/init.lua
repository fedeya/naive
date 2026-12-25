-- Documentation for people (:help) and agents (naive_help). A plugin adds pages
-- by shipping doc/*.md in a directory of the runtimepath.
local index = require("naive.help.index")

local M = {}

-- Bundled pages to leave out. This one describes ideas that do not exist yet.
---@type table<string, boolean>
M.hidden = { ["docs/vision.md"] = true }

local function extend(list, more)
  for _, item in ipairs(more) do list[#list + 1] = item end
end

---@type Naive.HelpTopic[]?
local bundled

local function build()
  local source = require("naive.source")
  local names, annotated = {}, {}
  for file in pairs(source) do names[#names + 1] = file end
  table.sort(names)
  local topics = {}
  for _, file in ipairs(names) do
    local page = file:match("^docs/(.+)%.md$") or file:match("^(README)%.md$")
    if page and not M.hidden[file] then
      extend(topics, index.markdown(naive.str.lower(page), source[file], file))
    elseif file:match("^runtime/") and not file:match("^runtime/lua/naive/backends/") then
      annotated[file] = source[file]
    end
  end
  extend(topics, index.api(annotated))
  return topics
end

---Every topic, plugins first. Reads plugin pages again on each call.
---@return Naive.HelpTopic[]
function M.topics()
  local topics = {}
  for _, path in ipairs(naive.runtimepath.find("doc/*.md")) do
    local file <close> = io.open(path, "rb")
    local text = file and file:read("a")
    if text then extend(topics, index.markdown(naive.str.lower(path:match("([^/]+)%.md$")), text, path)) end
  end
  bundled = bundled or build()
  extend(topics, bundled)
  return topics
end

-- Accept a tag, a link copied from a page or a name copied from Lua.
local function normalize(query)
  query = query:gsub("^[%s`]+", ""):gsub("[%s`]+$", "")
  query = query:gsub('^require%(?%s*["\']([%w_.-]+)["\']%s*%)?', "%1"):gsub(":", "."):gsub("%b()$", "")
  return (query:gsub("^[./]*docs/", ""):gsub("^%.%.?/", ""):gsub("%.md$", ""):gsub("%.md#", "#"))
end

---Find a topic by its exact name. Several can share one across plugins and Lua modules.
---@param query string
---@return Naive.HelpTopic[]
function M.get(query, topics)
  local name = normalize(query)
  local lower, found = naive.str.lower(name), {}
  for _, topic in ipairs(topics or M.topics()) do
    local match = topic.tag == name or topic.kind ~= "api" and topic.tag == lower or topic.class == name
    for _, anchor in ipairs(topic.anchors or {}) do match = match or anchor == lower end
    if lower:sub(1, 1) == "#" and not match and topic.kind ~= "api" then
      match = topic.tag:sub(-#lower) == lower
      for _, anchor in ipairs(topic.anchors or {}) do match = match or anchor:sub(-#lower) == lower end
    end
    if match then found[#found + 1] = topic end
  end
  return found
end

local ignored = {}
for word in ("a an and are at be by can do does for from how i in is it my of on or that the this to use what when where with you your"):gmatch("%S+") do
  ignored[word] = true
end

-- Cut common endings so "worktrees" finds "worktree". Matches start at a word.
local function terms(query)
  local list, seen = {}, {}
  for word in naive.str.lower(query):gmatch("[%w\x80-\xff]+") do
    if not ignored[word] and not seen[word] then
      seen[word] = true
      if #word > 5 then word = word:gsub("ing$", ""):gsub("ed$", "") end
      if #word > 3 then word = word:gsub("ies$", "y"):gsub("s$", "") end
      list[#list + 1] = "%f[%w\x80-\xff]" .. word
    end
  end
  return list
end

local function count(text, pattern, limit)
  local n = 0
  for _ in text:gmatch(pattern) do
    n = n + 1
    if n == limit then break end
  end
  return n
end

---The first sentence of a topic.
---@param topic Naive.HelpTopic
---@return string
function M.summary(topic)
  local text = topic.text:gsub("```.-```", "")
  for line in text:gmatch("[^\n]+") do
    if not line:match("^|") and line:find("%w") then
      line = line:gsub("%[([^%]]*)%]%b()", "%1"):gsub("^[%s>*-]+", ""):gsub("^%d+%.%s+", ""):gsub("%*%*", "")
      line = line:match("^(.-[.:])%s") or line
      if #line > 160 then line = line:sub(1, (utf8.offset(line, 0, 158) or 158) - 1) .. "…" end
      return line
    end
  end
  return ""
end

---Rank topics by the words they share with the query. Titles count most.
---@param query string
---@param limit? integer
---@return Naive.HelpTopic[]
function M.search(query, limit, topics)
  topics = topics or M.topics()
  local words = terms(query)
  local scores, rare = {}, {}
  for w, word in ipairs(words) do
    local hits = 0
    for i, topic in ipairs(topics) do
      topic.lower = topic.lower or {
        title = naive.str.lower((topic.tag .. " " .. topic.title):gsub("(%l)(%u)", "%1 %2"):gsub("_", " ")),
        text = naive.str.lower(topic.text),
      }
      local title, body = topic.lower.title:find(word) and 1 or 0, count(topic.lower.text, word, 8)
      if title + body > 0 then
        hits = hits + 1
        scores[i] = scores[i] or {}
        -- Long sections repeat every word. Compare them by density.
        scores[i][w] = title * 3 + body * 2.2 / (body + 0.4 + #topic.text / 1500)
      end
    end
    rare[w] = math.log(1 + #topics / (hits + 1))
  end
  local ranked = {}
  for i, row in pairs(scores) do
    local score, matched = 0, 0
    for w, value in pairs(row) do score, matched = score + value * rare[w], matched + 1 end
    local topic = topics[i]
    if topic.kind ~= "api" then
      score = score * 1.6
    elseif topic.tag:match("^Naive%.") then
      score = score * 0.5 -- Mostly fields of a type that another topic explains.
    end
    ranked[#ranked + 1] = { topic = topic, score = score * (matched / #words) ^ 2, order = i }
  end
  table.sort(ranked, function(a, b)
    if a.score == b.score then return a.order < b.order end
    return a.score > b.score
  end)
  local found = {}
  for i = 1, math.min(#ranked, limit or 12) do found[i] = ranked[i].topic end
  return found
end

---Topics whose tag starts with the text, followed by matches for its words.
---@param text string
---@param limit integer
---@return Naive.HelpTopic[]
function M.complete(text, limit, topics)
  topics = topics or M.topics()
  local prefix, found, seen = naive.str.lower(normalize(text)), {}, {}
  local function add(topic)
    if #found < limit and not seen[topic] then
      seen[topic], found[#found + 1] = true, topic
    end
  end
  for _, topic in ipairs(topics) do
    if naive.str.lower(topic.tag) == prefix then add(topic) end
  end
  for _, topic in ipairs(topics) do
    if naive.str.lower(topic.tag):sub(1, #prefix) == prefix then add(topic) end
  end
  for _, topic in ipairs(M.search(text, limit, topics)) do add(topic) end
  return found
end

local function size(topic)
  local total = #topic.text
  for _, child in ipairs(topic.children) do total = total + size(child) end
  return total
end

---One line that names a topic and says what it is.
---@param topic Naive.HelpTopic
---@return string
function M.describe(topic)
  local summary = M.summary(topic)
  local name = topic.signature or topic.tag
  return "`" .. name:gsub("`", "") .. "`" .. (summary ~= "" and " · " .. summary or "")
end

---A topic as Markdown. Short sections include their children. Other topics list them.
---@param topic Naive.HelpTopic
---@param plain? boolean Leave out the list, for a view that draws its own.
---@return string markdown
---@return Naive.HelpTopic[] listed Children that only appear by name.
function M.markdown(topic, plain)
  local parts, listed = {}, {}
  local whole = topic.kind ~= "api" and size(topic) <= 6000
  local function add(item, level)
    parts[#parts + 1] = ("#"):rep(level) .. " " .. item.title
    if item.text ~= "" then parts[#parts + 1] = item.text end
    if whole then
      for _, child in ipairs(item.children) do add(child, math.min(level + 1, 6)) end
    end
  end
  add(topic, 1)
  if not whole and #topic.children > 0 then
    local lines = {}
    for _, child in ipairs(topic.children) do
      listed[#listed + 1] = child
      lines[#lines + 1] = "- " .. M.describe(child)
    end
    if not plain then parts[#parts + 1] = table.concat(lines, "\n") end
  end
  return table.concat(parts, "\n\n"), listed
end

---Other topics worth reading next. Pages that explain an API, or links in the text.
---@param topic Naive.HelpTopic
---@param text string
---@return Naive.HelpTopic[]
function M.related(topic, text, topics)
  topics = topics or M.topics()
  local found, seen = {}, { [topic] = true }
  local function add(item)
    if not seen[item] and #found < 12 then
      seen[item], found[#found + 1] = true, item
    end
  end
  if topic.kind == "api" then
    local name = topic.title:gsub("%p", "%%%0") .. "%f[^%w_]"
    local file = topic.file and "/" .. topic.file:gsub("%p", "%%%0") .. "%)"
    for _, item in ipairs(topics) do
      if item.kind ~= "api" and (item.text:find(name) or topic.title:find("^require") and item.text:find(file)) then add(item) end
    end
    return found
  end
  for target in text:gmatch("%]%(([^)%s]+%.md[^)%s]*)%)") do
    if not target:match("^%a+:") then
      for _, item in ipairs(M.get(target, topics)) do add(item) end
    end
  end
  return found
end

return M
