-- Split Markdown pages and Lua annotations into topics that can be read alone.
---@class Naive.HelpTopic
---@field tag string What to ask for, such as `ui#colors` or `naive.keymap.set`.
---@field title string
---@field kind "page"|"section"|"api"
---@field text string Markdown without the text of its children.
---@field children Naive.HelpTopic[]
---@field signature? string One line for an API.
---@field file? string Path in the repository or on disk.

local M = {}

local function lines(text) return (text:gsub("\r", "") .. "\n"):gmatch("(.-)\n") end

local function topic(tag, title, kind, file)
  return { tag = tag, title = title, kind = kind, file = file, text = "", children = {} }
end

-- Match the anchors GitHub gives to headings, so links in the docs are tags.
function M.slug(title)
  return (naive.str.lower(title):gsub("[^%w%s_\x80-\xff-]", ""):gsub("%s", "-"))
end

local function trim(text) return (text:gsub("^%s+", ""):gsub("%s+$", "")) end

---@param name string File name without the extension.
---@param text string
---@param file string
---@return Naive.HelpTopic[] topics The page comes first.
function M.markdown(name, text, file)
  local page = topic(name, name, "page", file)
  local topics, open, seen = { page }, { page }, {}
  local current, body, fence, anchors = page, {}, nil, {}
  local function finish()
    -- Links must also work once the section is away from its page.
    current.text = trim(table.concat(body, "\n")):gsub("%]%(#", "](" .. name .. ".md#")
    body = {}
  end
  for line in lines(text) do
    local mark = line:match("^%s*(```+)") or line:match("^%s*(~~~+)")
    if mark and not fence then
      fence = mark
    elseif mark and mark:sub(1, #fence) == fence and line:match("^%s*[`~]+%s*$") then
      fence = nil
    end
    local level, title
    if not fence then level, title = line:match("^(#+)%s+(.-)%s*#*$") end
    local anchor = not fence and line:match('^<a id="([^"]+)"></a>%s*$')
    if anchor then
      anchors[#anchors + 1] = anchor
    elseif level and #level == 1 and current == page and page.title == name then
      page.title = title
    elseif level and #level <= 6 then
      finish()
      title = title:gsub("%[([^%]]*)%]%b()", "%1")
      local slug = M.slug(title)
      seen[slug] = (seen[slug] or -1) + 1
      if seen[slug] > 0 then slug = slug .. "-" .. seen[slug] end
      current = topic(name .. "#" .. slug, title:gsub("`", ""), "section", file)
      for depth = #level, #open do open[depth] = nil end
      local parent = page
      for depth = 1, #level - 1 do parent = open[depth] or parent end
      parent.children[#parent.children + 1] = current
      -- Skipped levels keep the nearest parent.
      for depth = #open + 1, #level - 1 do open[depth] = parent end
      open[#level] = current
      topics[#topics + 1] = current
    else
      body[#body + 1] = line
    end
    if #anchors > 0 and not anchor and line ~= "" then
      current.anchors = current.anchors or {}
      for _, id in ipairs(anchors) do table.insert(current.anchors, name .. "#" .. id) end
      anchors = {}
    end
  end
  finish()
  return topics
end

local function code(text) return "```lua\n" .. text .. "\n```" end

-- Read what the editor annotations say. Types stay as they are written.
local function annotations(file, text, classes, module)
  local class, doc, owner = nil, {}, {}
  for line in lines(text) do
    local comment = line:match("^%-%-%-(.*)$")
    local instance = line:match("^%-%-%-@type ([%w_.]+)$")
    local name, parent = line:match("^%-%-%-@class ([%w_.]+)[^:]*:?%s*([%w_.]*)")
    local field, rest = line:match("^%-%-%-@field ([%w_]+%??) (.*)$")
    local alias, value = line:match("^%-%-%-@alias ([%w_.]+)%s*(.*)$")
    if name then
      class = classes[name] or { name = name, members = {}, file = file }
      class.parent = parent ~= "" and parent or class.parent
      class.doc = trim(table.concat(doc, "\n"))
      classes[name], doc = class, {}
    elseif field then
      if class then class.members[#class.members + 1] = { name = field:gsub("%?$", ""), type = rest, optional = field:sub(-1) == "?" } end
    elseif alias then
      classes[alias] = { name = alias, alias = value, doc = trim(table.concat(doc, "\n")), members = {}, file = file }
      class, doc = nil, {}
    elseif instance then
      class, doc = classes[instance] or { name = instance, members = {}, file = file }, {}
      classes[instance] = class
    elseif comment then
      doc[#doc + 1] = comment
    else
      local var = line:match("^local ([%w_]+) = [%w_({]")
      if var then owner[var], class = class or owner[var], nil end
      local target, sep, method, params = line:match("^function ([%w_]+)([.:])([%w_]+)(%b())")
      if not target then
        target, method, params = line:match("^([%w_]+)%.([%w_]+) = function(%b())")
        sep = "."
      end
      if method and method:sub(1, 1) ~= "_" then
        local fn = { name = method, params = params, sep = sep, doc = doc, target = target }
        if module then module.functions[#module.functions + 1] = fn end
      end
      local returned = line:match("^return ([%w_]+)$")
      if returned and module then module.var = returned end
      if line ~= "" then class, doc = nil, {} end
    end
  end
  if module then module.class = owner[module.var] end
end

-- Separate prose from the annotations that belong next to the signature.
local function describe(doc)
  local prose, types = {}, {}
  for _, line in ipairs(doc) do
    local list = line:match("^@") and types or prose
    list[#list + 1] = list == types and "---" .. line or line
  end
  return table.concat(prose, "\n"), types
end

-- A type ends at the first space outside brackets that does not continue it.
local function split_type(text)
  local depth, quoted = 0, false
  for i = 1, #text do
    local char = text:sub(i, i)
    if char == '"' then
      quoted = not quoted
    elseif not quoted and char:find("[%(%[{<]") then
      depth = depth + 1
    elseif not quoted and char:find("[%)%]}>]") then
      depth = depth - 1
    elseif char == " " and depth == 0 and not quoted and not text:sub(i - 1, i - 1):find("[:,|]") then
      return text:sub(1, i - 1), text:sub(i + 1)
    end
  end
  return text, ""
end

local function member(owner, tag, title, signature, prose, file)
  local item = topic(tag, title, "api", file)
  item.signature = signature:match("[^\n]+$")
  item.text = code(signature) .. (prose ~= "" and "\n\n" .. prose or "")
  owner.children[#owner.children + 1] = item
  return item
end

---@param sources table<string, string> Annotated Lua by repository path.
---@return Naive.HelpTopic[]
function M.api(sources)
  local classes, modules, topics, names = {}, {}, {}, {}
  for file in pairs(sources) do names[#names + 1] = file end
  table.sort(names)
  for _, file in ipairs(names) do
    local path = file:match("^runtime/lua/(.+)%.lua$")
    local module
    if path then
      module = { name = path:gsub("/init$", ""):gsub("/", "."), file = file, functions = {} }
      modules[#modules + 1] = module
    end
    annotations(file, sources[file], classes, module)
  end

  local placed = {}
  local function fields(owner, class, prefix)
    for _, field in ipairs(class.members) do
      local name, kind, prose = prefix .. "." .. field.name, split_type(field.type)
      member(owner, name, name, name .. (field.optional and "?" or "") .. ": " .. kind, prose, class.file)
    end
  end
  local function add(item)
    topics[#topics + 1] = item
    for _, child in ipairs(item.children) do topics[#topics + 1] = child end
  end
  local function functions(owner, module, prefix, call)
    for _, fn in ipairs(module.functions) do
      if fn.target == module.var then
        local prose, types = describe(fn.doc)
        local tag, known = prefix .. "." .. fn.name, nil
        for _, child in ipairs(owner.children) do known = child.tag == tag and child or known end
        if known then
          -- The field already has the full type.
          if prose ~= "" then known.text = known.text .. "\n\n" .. prose end
        else
          types[#types + 1] = call .. fn.sep .. fn.name .. fn.params
          member(owner, tag, call .. fn.sep .. fn.name, table.concat(types, "\n"), prose, module.file)
        end
      end
    end
  end

  -- Name classes by where a plugin reaches them. The rest keep their own name.
  local function place(path, class)
    if placed[class.name] then return end
    placed[class.name] = path
    local item = topic(path, path, "api", class.file)
    item.text, item.class = class.doc or "", class.name
    for _, field in ipairs(class.members) do
      local target = classes[(field.type .. " "):match("^([%w_.]+) ")]
      local nested = target and not target.alias and place(path .. "." .. field.name, target)
      if nested then
        item.children[#item.children + 1] = nested
      else
        fields(item, { members = { field }, file = class.file }, path)
      end
    end
    for _, module in ipairs(modules) do
      if module.class == class then
        functions(item, module, path, path)
        module.placed = path
      end
    end
    topics[#topics + 1] = item
    for _, child in ipairs(item.children) do
      if #child.children == 0 then topics[#topics + 1] = child end
    end
    return item
  end
  if classes["Naive.Host"] then place("naive", classes["Naive.Host"]) end

  local rest = {}
  for name in pairs(classes) do
    if not placed[name] then rest[#rest + 1] = name end
  end
  table.sort(rest)
  for _, name in ipairs(rest) do
    local class = classes[name]
    local item = topic(name, name, "api", class.file)
    item.text = class.doc
    if class.alias then item.text = trim(code(name .. " = " .. class.alias) .. "\n\n" .. class.doc) end
    if class.parent then item.text = trim("Extends `" .. class.parent .. "`.\n\n" .. item.text) end
    fields(item, class, name)
    add(item)
  end
  for _, module in ipairs(modules) do
    if not module.placed and #module.functions > 0 then
      local call = ('require("%s")'):format(module.name)
      local item = topic(module.name, call, "api", module.file)
      functions(item, module, module.name, call)
      if #item.children > 0 then add(item) end
    end
  end
  return topics
end

return M
