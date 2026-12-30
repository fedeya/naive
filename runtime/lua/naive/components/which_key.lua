local ui = require("naive.ui")
local width = naive.str.width

---@type table<string, string>
local labels = {
  ["prompt.insert"] = "Edit prompt",
  ["quit"] = "Quit",
  ["turn.interrupt"] = "Interrupt turn",
  ["transcript.up"] = "Move up",
  ["transcript.down"] = "Move down",
  ["transcript.scroll_up"] = "Scroll up a quarter of a page",
  ["transcript.scroll_down"] = "Scroll down a quarter of a page",
  ["transcript.page_up"] = "Scroll up one page",
  ["transcript.page_down"] = "Scroll down one page",
  ["transcript.first"] = "Go to first block",
  ["transcript.follow"] = "Follow output",
  ["panels.left"] = "Focus left",
  ["panels.right"] = "Focus right",
  ["panels.up"] = "Focus up",
  ["panels.down"] = "Focus down",
  ["sessions.alternate"] = "Last session",
  ["sessions.previous"] = "Previous session",
  ["sessions.next"] = "Next session",
  ["sessions.new"] = "New session",
  ["projects.pick"] = "Switch project",
}

---@param keys string
---@return string[]
local function tokens(keys)
  local list, i, len = {}, 1, #keys
  while i <= len do
    local tok = keys:match("^<[Cc]%-.>", i) or keys:match("^<CR>", i) or keys:match("^<Tab>", i)
    if tok then
      list[#list + 1] = tok
      i = i + #tok
    else
      local next_i = utf8.offset(keys, 2, i) or (len + 1)
      list[#list + 1] = keys:sub(i, next_i - 1)
      i = next_i
    end
  end
  return list
end

---@param token string
---@return string
local function format_token(token)
  if token == " " then return "Space" end
  local ctrl = token:match("^<[Cc]%-(.)>$")
  if ctrl then return "Ctrl-" .. (ctrl == "6" and "^" or ctrl:lower()) end
  if token == "<CR>" then return "Enter" end
  if token == "<Tab>" then return "Tab" end
  return token
end

---@param keys string
---@return string
local function display(keys)
  local parts = {}
  for _, tok in ipairs(tokens(keys)) do
    parts[#parts + 1] = format_token(tok)
  end
  return table.concat(parts, " ")
end

---@param keys string
---@return string
local function normalize_group(keys)
  return (keys:gsub("<[Cc]%-(.)>", function(ch) return "<C-" .. (ch == "6" and "^" or ch:lower()) .. ">" end))
end

---@param ctx Naive.KeyContext
---@return Naive.FloatView?
return function(ctx)
  if ctx.width < 24 or ctx.height < 7 then return end
  local available, capacity = ctx.width - 4, ctx.height - 4
  ---@type table<string, string>
  local groups = {}
  for keys, name in pairs(naive.g.which_key_groups or {}) do
    local normalized, count = keys:gsub("^<prefix>", "<leader>")
    if (count == 1) == ctx.global then
      local expanded = normalize_group(normalized:gsub("<leader>", function() return naive.g.mapleader end))
      groups[expanded] = name
    end
  end
  ---@type table<string, boolean>, {key: string, name: string, label: string, group: boolean}[]
  local seen, entries = {}, {}
  local digits = 0
  for _, match in ipairs(ctx.matches) do
    if match.keys:match("^[1-9]$") and match.desc == "Tab " .. match.keys then
      digits = digits + 1
    end
  end
  local key_width, label_width = 0, 0
  for _, match in ipairs(ctx.matches) do
    local key = tokens(match.keys)[1]
    if digits == 9 and key:match("^[1-9]$") then
      key = "1-9"
      match = { keys = key, desc = "Select tab" }
    end
    if not seen[key] then
      seen[key] = true
      local group = key ~= match.keys
      local label = labels[match.desc] or match.desc or "Lua callback"
      if group then label = "+ " .. (groups[ctx.prefix .. key] or "More") end
      local name = key == "1-9" and key or format_token(key)
      key_width = math.max(key_width, width(name))
      label_width = math.max(label_width, width(label))
      entries[#entries + 1] = { key = key, name = name, label = label, group = group }
    end
  end
  if #entries == 0 then return end
  local function rank(entry)
    if entry.key == " " then return 0 end
    if entry.group then return 1 end
    if entry.key:match("^%l$") then return 2 end
    return 3
  end
  table.sort(entries, function(a, b)
    if rank(a) ~= rank(b) then return rank(a) < rank(b) end
    local left, right = a.key:lower(), b.key:lower()
    if left ~= right then return left < right end
    return a.key > b.key
  end)

  local title = display(ctx.prefix)
  if ctx.global and naive.g.prefix then
    local rest = display(ctx.prefix:sub(#naive.g.mapleader + 1))
    title = "Ctrl-" .. naive.g.prefix:sub(4, 4):lower() .. (rest == "" and "" or " " .. rest)
  end
  if groups[ctx.prefix] then title = title .. " · " .. groups[ctx.prefix] end
  ---@type Naive.Span[][]
  local lines = {}
  local column = key_width + 2 + label_width + 3
  local columns = math.min(math.ceil(#entries / capacity), math.max(1, (available + 3) // column))
  local rows = math.min(capacity, math.ceil(#entries / columns))
  local limit = rows * columns
  for i, entry in ipairs(entries) do
    local row = (i - 1) % rows + 1
    local line = lines[row] or {}
    lines[row] = line
    if i > rows then
      local previous = entries[i - rows]
      line[#line + 1] = ui.span(string.rep(" ", label_width - width(previous.label) + 3))
    end
    if i == limit and #entries > limit then
      local names = {}
      for j = i, #entries do names[#names + 1] = entries[j].name end
      line[#line + 1] = ui.span("… " .. table.concat(names, " "), "info")
      break
    end
    line[#line + 1] = ui.span(entry.name .. string.rep(" ", key_width - width(entry.name) + 2), "accent")
    line[#line + 1] = ui.span(entry.label, entry.group and "info" or "text")
  end
  local cells = width(title) + 2
  for _, line in ipairs(lines) do
    local n = 0
    for _, span in ipairs(line) do n = n + width(span.text) end
    cells = math.max(cells, n)
  end
  cells = math.min(cells, available) + 4
  local top = #lines + 4 < ctx.height and 1 or 0
  local height = #lines + 3 + top
  local view = ui.card {
    width = cells, height = height, title = title, inset = true, pad = { top, 0 },
    ui.column { ui.text("", { height = 1 }), ui.text(lines) },
  }
  return { anchor = "bottom-right", y = 1, width = cells, height = height, background = "popover", view = view }
end
