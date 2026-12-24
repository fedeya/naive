-- Strip editor positions and Markdown fragments from local paths.
return function(value, markdown, code)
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
