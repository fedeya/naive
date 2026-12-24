local M = {}

-- Strip editor positions and Markdown fragments from local paths.
local function target(value, markdown, code)
  if value:find("%c") then return end
  if value:lower():match("^https?://[^/?#%s]") then return value end

  local path = value:gsub(":%d+:%d+$", ""):gsub(":%d+$", ""):gsub("#L%d+[%dLC%-]*$", "")
  local file = path:match("^file://localhost(/.*)") or path:match("^file://(/.*)")
  if file then
    path = file
  elseif path:match("^[%a][%w+.-]*:") or path:match("^//") then
    return
  elseif not markdown and not path:match("^/") and not path:match("^%.%.?/") and not path:match("^~/") then
    -- Avoid treating ordinary prose and domain names as relative files.
    if not (code or path ~= value or path:find("/", 1, true)) or not path:match("%.[%w_-]+$") then return end
  end
  if file or markdown then
    path = path:gsub("[?#].*$", ""):gsub("%%(%x%x)", function(hex) return string.char(tonumber(hex, 16)) end)
  end
  if path == "" or path:find("%c") or not utf8.len(path) then return end
  if path:sub(1, 2) == "~/" then
    local home = os.getenv("HOME")
    if not home then return end
    path = home .. path:sub(2)
  end
  if path:sub(1, 1) == "/" then return path end
  return "./" .. path:gsub("^%./", "")
end

-- Rendering can happen outside an action. Resolve the working directory
-- when the user clicks or opens the picker.
local function resolve(link)
  if link:sub(1, 2) ~= "./" then return link end
  return naive.projects.current():gsub("/$", "") .. link:sub(2)
end

-- Read source text so line wrapping never splits a target. Keep parentheses
-- inside URLs and use the destination even when a label looks like a link.
local function collect(text, add)
  local from = 1
  local function plain(chunk)
    for prefix, pos, word in chunk:gmatch("([`<]?)()([^%s%c<>\"'`|{}]+)") do
      if prefix == "" then
        local skip = #word:match("^[(*]*")
        pos = pos + skip
        word = word:sub(skip + 1):gsub("[.,;:!?*~]+$", "")
        if word:sub(-1) == ")" then
          local _, left = word:gsub("%(", "")
          local _, right = word:gsub("%)", "")
          if right > left then word = word:sub(1, -2) end
        end
      end
      if word ~= "/" and word:find("[/.]") then
        local first = from + pos - 1
        add(target(word, false, prefix == "`"), first, first + #word - 1)
      end
    end
  end

  for first, link, after in text:gmatch("()%[[^%[%]\r\n]*%](%b())()") do
    plain(text:sub(from, first - 1))
    local value = link:sub(2, -2):gsub('%s+"[^"]*"$', "")
    add(target(value:match("^<(.*)>$") or value, true), first, after - 1)
    from = after
  end
  plain(text:sub(from))
end

function M.actions(kind, text)
  local actions = {}
  if kind == "message" then
    collect(text, function(link, first, last)
      if link then
        actions[#actions + 1] = { first = first, last = last, value = link, underline = true }
      end
    end)
  end
  return actions
end

local program
function M.open(link)
  if not link then return end
  link = resolve(link)
  if not program then
    local platform = naive.system({ "uname", "-s" }, { cwd = "/" })
    if platform.error or platform.code ~= 0 then
      return naive.notify("Cannot open link · " .. (platform.error or "uname failed"))
    end
    program = platform.stdout:match("^Darwin") and "open" or "xdg-open"
  end
  local result = naive.system({ program, link }, { cwd = "/" })
  if result.error or result.code ~= 0 then
    naive.notify("Cannot open link · " .. (result.error or result.stderr:match("[^\r\n]+") or program))
  end
end

function M.pick()
  local id = naive.windows.session()
  if id == 0 then return naive.notify("Open a session first") end
  local turns, reason = naive.sessions.turns(id)
  if not turns then
    return naive.notify(reason and reason ~= "loading" and reason or "History loading · try again when ready")
  end

  local links, seen = {}, {}
  local function add(link)
    if not link then return end
    link = resolve(link)
    if not seen[link] then
      links[#links + 1] = link
      seen[link] = true
    end
  end
  for i = #turns, 1, -1 do
    local items = turns[i].items
    for j = #items, 1, -1 do
      local item = items[j]
      if item.kind == "message" and item.text then collect(item.text, add) end
    end
  end
  if #links == 0 then return naive.notify("No links in agent replies") end
  naive.ui.select(links, {
    prompt = "Agent links", action = "open", placeholder = "Filter files and URLs…",
    preview = function(link) return link end,
  }, M.open)
end

return M
