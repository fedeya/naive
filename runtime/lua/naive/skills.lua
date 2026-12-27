---Agent Skills that Naive lists for the agent of each session. A skill is a
---folder with a SKILL.md, whose front matter names and describes it.
---@class Naive.Skills
local M = {}
---False hides the name, including a skill found in a plugin directory.
---@type {name: string, source: string|false|fun(ctx: Naive.AgentContext): string?}[]
local entries = {}

M.intro = "Naive skills are folders of instructions for one kind of task. Before a task that matches a "
  .. "description below, or when the user names a skill, read its SKILL.md and follow it. Resolve relative "
  .. "paths against the folder of that file."

---@param value string
---@return string
local function scalar(value)
  local double = value:match('^"(.*)"$') or value:match('^"(.*)"%s+#.*$')
  if double then return (double:gsub("\\(.)", { n = " ", t = " ", ['"'] = '"', ["\\"] = "\\" })) end
  local single = value:match("^'(.*)'$") or value:match("^'(.*)'%s+#.*$")
  if single then return (single:gsub("''", "'")) end
  if value:match("^[|>][+-]?%d*$") then return "" end
  return (value:gsub("%s+#.*$", ""))
end

---Read the top-level text fields of the front matter. Enough for name and
---description without a YAML parser.
---@param text string
---@return table<string, string>
local function front_matter(text)
  local fields, key, opened = {}, nil, false
  for line in (text:gsub("^\239\187\191", "") .. "\n"):gmatch("(.-)\r?\n") do
    if not opened then
      if not line:match("^%-%-%-%s*$") then break end
      opened = true
    elseif line:match("^%-%-%-%s*$") or line:match("^%.%.%.%s*$") then
      break
    else
      local name, value = line:match("^([%w_-]+):%s*(.-)%s*$")
      if name then
        key, fields[name] = name, scalar(value)
      elseif key and line:match("^%s+%S") then
        local more = line:match("^%s*(.-)%s*$")
        fields[key] = fields[key] == "" and more or fields[key] .. " " .. more
      elseif line:match("%S") then
        key = nil
      end
    end
  end
  return fields
end

---@param path string A skill folder or its SKILL.md.
---@return string
local function file(path)
  assert(type(path) == "string", "expected the path of a skill folder")
  if path:sub(1, 2) == "~/" then path = os.getenv("HOME") .. path:sub(2) end
  assert(path:sub(1, 1) == "/", "Expected an absolute path or one starting with ~/ · " .. path)
  if path:match("/SKILL%.md$") then return path end
  return (path:gsub("/+$", "")) .. "/SKILL.md"
end

---@param name? string Overrides the name in the file.
---@param path string
---@return Naive.Skill
local function load(name, path)
  path = file(path)
  local dir = path:match("^(.*)/SKILL%.md$")
  local skill = { name = name or dir:match("[^/]+$"), path = path, dir = dir }
  local handle = io.open(path, "rb")
  if not handle then
    skill.problem = "SKILL.md not found"
    return skill
  end
  local fields = front_matter(handle:read(16384) or "")
  handle:close()
  local own = fields.name
  if not name and own and #own <= 64 and own:match("^[%w][%w_.-]*$") then skill.name = own end
  local description = (fields.description or ""):gsub("%s+", " "):match("^%s*(.-)%s*$")
  if description == "" then
    skill.problem = "No description, so agents cannot tell when to use it"
    return skill
  end
  if #description > 1024 then description = description:sub(1, utf8.offset(description, 0, 1022) - 1) .. "…" end
  skill.description = description
  return skill
end

---@param name string
---@param source string|false|fun(ctx: Naive.AgentContext): string?
local function set(name, source)
  assert(type(name) == "string" and #name <= 64 and name:match("^[%w][%w_.-]*$"), "invalid skill name")
  for _, entry in ipairs(entries) do
    if entry.name == name then
      entry.source = source
      return
    end
  end
  entries[#entries + 1] = { name = name, source = source }
end

---@param name string
---@param source string|fun(ctx: Naive.AgentContext): string? A skill folder, or its SKILL.md.
function M.add(name, source)
  if type(source) ~= "function" then file(source) end
  set(name, source)
end

---Hide a skill, whether it was added or found in a plugin directory.
---@param name string
function M.remove(name) set(name, false) end

---Skills for one session. Added ones come first, then `skills/*/SKILL.md` in
---the directory of init.lua and in each plugin directory. The first skill with
---a name wins.
---@param ctx Naive.AgentContext
---@return Naive.Skill[]
function M.resolve(ctx)
  local skills, seen = {}, {}
  for _, entry in ipairs(entries) do
    seen[entry.name] = true
    local path = entry.source
    if type(path) == "function" then path = path(ctx) end
    if path then skills[#skills + 1] = load(entry.name, path) end
  end
  for _, path in ipairs(naive.runtimepath.find("skills/*/SKILL.md")) do
    local skill = load(nil, path)
    if not seen[skill.name] then
      seen[skill.name] = true
      skills[#skills + 1] = skill
    end
  end
  return skills
end

---The text of the bundled `skills` instruction.
---@param ctx Naive.AgentContext
---@return string?
function M.instructions(ctx)
  local lines = { M.intro }
  for _, skill in ipairs(M.resolve(ctx)) do
    if not skill.problem then lines[#lines + 1] = ("- %s: %s (%s)"):format(skill.name, skill.description, skill.path) end
  end
  if #lines > 1 then return table.concat(lines, "\n") end
end

function M.show()
  local ctx = naive.tools.active()
  if not ctx then return naive.notify("Open a session first") end
  local host = require("naive.projects").active_host()
  if host then return naive.notify("The skills of this session are on " .. host) end
  local previews = {}
  local request = naive.ui.loader(function(_, path)
    if previews[path] then return end
    local handle <close> = io.open(path, "rb")
    local text = handle and handle:read(65536) or ""
    previews[path] = text:gsub("^\239\187\191", ""):match("^%-%-%-[^\n]*\n.-\n%-%-%-[^\n]*\n(.*)$") or text
    naive.ui.redraw()
  end)
  naive.ui.select(M.resolve(ctx), {
    header = "Skills for this session", action = "open", expanded = true, search_detail = true,
    empty = "No skills · add a folder under skills/ beside init.lua",
    format_item = function(skill) return skill.name, skill.problem or skill.description end,
    preview = function(skill, size)
      local body = previews[skill.path]
      if not body then request("preview", skill.path) end
      local summary = skill.problem or skill.description
      return naive.ui.markdown(("`%s`\n\n> %s\n\n%s"):format(skill.path, summary, body or "Loading…"), size.width)
    end,
  }, function(skill)
    if skill and not skill.problem and not require("naive.editor").open(skill.path) then
      naive.notify("No editor available · " .. skill.path)
    end
  end)
end

return M
