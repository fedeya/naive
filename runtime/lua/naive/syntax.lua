local M = {}

---@type table<string, string>
M.filenames = {
  ["cargo.lock"] = "toml",
  ["cmakelists.txt"] = "cmake",
  containerfile = "docker",
  gemfile = "rb",
  gnumakefile = "make",
  podfile = "rb",
  rakefile = "rb",
  vagrantfile = "rb",
  [".bashrc"] = "bash",
  [".bash_profile"] = "bash",
  [".bash_logout"] = "bash",
  [".profile"] = "sh",
  [".zshrc"] = "bash",
  [".zprofile"] = "bash",
  [".zshenv"] = "bash",
  [".gitconfig"] = "ini",
  [".editorconfig"] = "ini",
  [".npmrc"] = "ini",
}

---Infer a syntax highlighter language tag from a file path or basename.
---@param path? string
---@return string
function M.language(path)
  if type(path) ~= "string" or path == "" then
    return ""
  end
  local name = path:match("[^/\\]+$") or path
  local lower = name:lower()
  if M.filenames[lower] then
    return M.filenames[lower]
  end
  if lower:match("^dockerfile%.") or lower:match("^containerfile%.") then
    return "docker"
  end
  if lower:match("^makefile%.") or lower:match("^gnumakefile%.") then
    return "make"
  end
  if lower == ".env" or lower:match("^%.env%.") then
    return "dotenv"
  end
  if lower:sub(1, 1) == "." and not lower:find(".", 2, true) then
    return lower:sub(2)
  end
  local ext = lower:match("%.([^.]+)$")
  if ext then
    return ext
  end
  return lower
end

local function split_lines(text)
  local lines, start = {}, 1
  while true do
    local nl = text:find("\n", start, true)
    local raw = nl and text:sub(start, nl - 1) or text:sub(start)
    if raw:sub(-1) == "\r" then raw = raw:sub(1, -2) end
    lines[#lines + 1] = raw
    if not nl then break end
    start = nl + 1
  end
  return lines
end

local function has_ansi_style(row)
  for _, span in ipairs(row) do
    if span.style or span.bold or span.italic then return true end
  end
  return false
end

---@param line string
---@return string?
function M.diagnostic(line)
  local trimmed = line:match("^%s*(.*)$")
  if trimmed:sub(1, 6) == "error:"
    or trimmed:sub(1, 6) == "error["
    or trimmed:sub(1, 6) == "fatal:"
    or trimmed:sub(1, 19) == "test result: FAILED"
    or trimmed:sub(-11) == " ... FAILED"
  then
    return "removed"
  elseif trimmed:sub(1, 8) == "warning:" then
    return "warning"
  elseif trimmed:sub(1, 15) == "test result: ok"
    or trimmed:sub(-7) == " ... ok"
  then
    return "success"
  end
end

---@param text string
---@param width? integer
---@return Naive.Line[]
function M.shell(text, width)
  local raw_lines = split_lines(text)
  local rows = naive.ui.ansi(text, width)
  local styled_line = {}
  for _, row in ipairs(rows) do
    local index = row.line
    if index and has_ansi_style(row) then styled_line[index] = true end
  end
  for _, row in ipairs(rows) do
    local index = row.line
    row.line = nil
    row.background = "code"
    if index and not styled_line[index] then
      local raw = raw_lines[index]
      if raw and not raw:find("\27", 1, true) then
        local tone = M.diagnostic(raw)
        if tone then
          for _, span in ipairs(row) do span.style = tone end
        end
      end
    end
  end
  return rows
end

---@param text string
---@return Naive.Line[]
function M.search(text)
  local raw_lines = split_lines(text)
  local ansi_rows = text:find("\27", 1, true) and naive.ui.ansi(text) or nil
  local out, previous = {}, nil
  for i, line in ipairs(raw_lines) do
    local arow = ansi_rows and ansi_rows[i]
    if arow and (line:find("\27", 1, true) or has_ansi_style(arow)) then
      arow.line = nil
      arow.background = "code"
      out[#out + 1] = arow
      previous = nil
    else
      local path, number, content = line:match("^([^:]+):(%d+):(.*)$")
      if path then
        if previous ~= path then
          out[#out + 1] = { { text = path, style = "info", bold = true }, background = "code" }
          previous = path
        end
        if #number <= 6 then
          local gutter = string.rep(" ", math.max(0, 4 - #number)) .. number .. "  "
          local row = content ~= "" and naive.syntax.highlight(content, M.language(path))[1] or {}
          row.line = nil
          row.prefix = gutter
          row.prefix_spans = { { text = gutter, style = "muted" } }
          row.continuation = string.rep(" ", #gutter)
          row.background = "code"
          out[#out + 1] = row
        else
          local row = naive.syntax.highlight(number .. ":" .. content, "")[1] or {}
          row.line = nil
          row.background = "code"
          out[#out + 1] = row
        end
      else
        previous = nil
        local row = line ~= "" and naive.syntax.highlight(line, "")[1] or {}
        row.line = nil
        row.background = "code"
        out[#out + 1] = row
      end
    end
  end
  return out
end

if naive and naive.syntax then
  naive.syntax.language = M.language
  naive.syntax.shell = M.shell
  naive.syntax.search = M.search
end

return M
