-- Strip editor positions and Markdown fragments from local paths. Return the
-- line and the column separately.
return function(value, markdown, code)
  if value:find("%c") then return end
  if value:lower():match("^https?://[^/?#%s]") then return value end

  local path, line, column = value:match("^(.-):(%d+):(%d+)$")
  if not path then path, line = value:match("^(.-):(%d+)$") end
  path = path or value
  local base, fragment = path:match("^(.-)#(L%d+[%dLC%-]*)$")
  if base then
    path = base
    if not line then line, column = fragment:match("^L(%d+)C?(%d*)") end
  end
  -- Drop numbers that are too large for an integer.
  line, column = math.tointeger(tonumber(line)), math.tointeger(tonumber(column))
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
  if path:sub(1, 1) ~= "/" then path = "./" .. path:gsub("^%./", "") end
  return path, line, column
end
