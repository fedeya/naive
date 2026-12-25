local help = require("naive.help")

-- Keep one answer well below the output limits of the agents.
local budget = 24000

local function page(text, first)
  local lines, size, total, last = {}, 0, 0, nil
  for line in (text .. "\n"):gmatch("(.-)\n") do
    total = total + 1
    if total >= first and not last then
      size = size + #line + 1
      if size > budget and #lines > 0 then
        last = total
      else
        lines[#lines + 1] = line
      end
    end
  end
  assert(first <= total, "The text has " .. total .. " lines")
  if last then lines[#lines + 1] = ("\n[Line %d of %d. Pass line=%d to continue.]"):format(last - 1, total, last) end
  return table.concat(lines, "\n")
end

local function tags(topics)
  local lines = {}
  for i, topic in ipairs(topics) do
    lines[i] = "- " .. help.describe(topic)
  end
  return table.concat(lines, "\n")
end

local function contents()
  local parts, apis = { "# Naive help", "Pass any of these names as `query`, or a few words to search." }, {}
  for _, topic in ipairs(help.topics()) do
    if topic.kind == "page" then
      local sections = {}
      for i, child in ipairs(topic.children) do sections[i] = "`" .. child.tag .. "`" end
      parts[#parts + 1] = ("**`%s`** %s\n%s"):format(topic.tag, topic.title, table.concat(sections, ", "))
    elseif #topic.children > 0 and topic.tag:match("^naive%.%l+$") and topic.title == topic.tag then
      apis[#apis + 1] = "`" .. topic.tag .. "`"
    end
  end
  parts[#parts + 1] = "**`naive`** Lua API\n" .. table.concat(apis, ", ")
  return table.concat(parts, "\n\n")
end

-- The docs link to bundled code. Read it by path or by module name.
local function source(query)
  local files = require("naive.source")
  local path = query:gsub("^[./]*", ""):gsub("#.*$", "")
  local module = "runtime/lua/" .. path:gsub("%.", "/")
  for _, name in ipairs({ path, module .. ".lua", module .. "/init.lua" }) do
    if files[name] and not name:match("%.md$") then return name, files[name] end
  end
end

local function answer(query)
  if not query then return contents() end
  local topics = help.topics()
  local found = help.get(query, topics)
  if #found > 0 then
    local parts = {}
    for i, topic in ipairs(found) do
      local text = help.markdown(topic)
      if topic.kind == "api" then
        local related = help.related(topic, text, topics)
        if #related > 0 then text = text .. "\n\nExplained in:\n" .. tags(related) end
      end
      if topic.file then text = text .. "\n\nSource: `" .. topic.file .. "`" end
      parts[i] = text
    end
    return table.concat(parts, "\n\n---\n\n")
  end
  local name, text = source(query)
  if name then return "`" .. name .. "`\n\n" .. text end
  found = help.search(query, 12, topics)
  if #found == 0 then return "Nothing matches. Try other words, or omit `query` for the contents." end
  local intro = query:find("^%S*[#./]%S*$") and "No topic has that exact name. " or ""
  return intro .. "Closest matches:\n\n" .. tags(found)
end

naive.tools.register("naive_help", {
  description = "Read the documentation of the running Naive version: its features, commands, shortcuts, configuration and Lua plugin API, plus the pages of installed plugins. Omit query for the contents.",
  instructions = "Before configuring, extending or explaining Naive, look it up with naive_help instead of guessing. It describes the running version. To change Naive itself, read the files in its checkout.",
  input_schema = {
    type = "object", additionalProperties = false,
    properties = {
      query = {
        type = "string",
        description = "A topic such as ui#key-preview, a Lua name such as naive.keymap.set, a link or source path from a page, or words to search.",
      },
      line = { type = "integer", minimum = 1, description = "First line to return, to continue a long answer." },
    },
  },
  run = function(_, args)
    for key in pairs(args) do assert(key == "query" or key == "line", "Unknown argument: " .. key) end
    local query, line = args.query, args.line or 1
    assert(query == nil or type(query) == "string", "Expected query as text")
    assert(math.type(line) == "integer" and line > 0, "Expected a positive line")
    return page(answer(query and query:find("%S") and query or nil), line)
  end,
})
