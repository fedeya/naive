-- Trusted code runs in the UI state, with the same permissions as init.lua.
local M = { interactive = true }

local function inspect(value, seen, depth)
  if type(value) == "string" then return ("%q"):format(value):gsub("\\\n", "\\n") end
  if type(value) ~= "table" then return tostring(value) end
  if seen[value] then return "<cycle>" end
  if depth == 6 then return "{...}" end
  seen[value] = true
  local rows, pad = {}, string.rep("  ", depth)
  for k, v in next, value do
    if seen.remaining == 0 then rows[#rows + 1] = "..." break end
    seen.remaining = seen.remaining - 1
    local key = type(k) == "string" and k:match("^[%a_][%w_]*$") and k
      or "[" .. inspect(k, seen, depth + 1) .. "]"
    rows[#rows + 1] = key .. " = " .. inspect(v, seen, depth + 1)
  end
  seen[value] = nil
  if #rows == 0 then return "{}" end
  table.sort(rows)
  return "{\n" .. pad .. "  " .. table.concat(rows, ",\n" .. pad .. "  ") .. "\n" .. pad .. "}"
end

function M.run(code, name)
  local output = {}
  local function write(pretty, ...)
    local fields = {}
    for i = 1, select("#", ...) do
      local value = select(i, ...)
      fields[i] = pretty and inspect(value, { remaining = 500 }, 0) or tostring(value)
    end
    if #fields > 0 then output[#output + 1] = table.concat(fields, "\t") end
  end
  local chunk, err
  if name then
    chunk, err = loadfile(name, "t")
  else
    chunk, err = load((code:gsub("^%s*=", "return ", 1)), "=:lua", "t")
  end
  if not chunk then error(err, 0) end
  -- Capture prints from required modules too, and restore the UI's printer on failure.
  local previous = print
  _G.print = function(...) write(false, ...) end
  local ok, failure = xpcall(function() write(true, chunk()) end, function(reason)
    return naive.traceback(tostring(reason))
  end)
  _G.print = previous
  if not ok then
    output[#output + 1] = failure
    error(table.concat(output, "\n"), 0)
  end
  return table.concat(output, "\n")
end

local function execute(code, path, back)
  if not M.interactive then return naive.notify("Use preview lua to run trusted code") end
  local view = require("naive.ui.lua")
  local ok, result, busy = naive.try_action(function() return M.run(code, path) end)
  local text = tostring(result)
  if text ~= "" then
    if busy then
      naive.defer(0, function() naive.notify(text) end)
    else
      view.output(text, not ok, back)
    end
  end
end

function M.command(code) execute(code) end
function M.file(path) execute(nil, path) end
function M.scratch()
  if not M.interactive then return naive.notify("Use preview lua to run trusted code") end
  require("naive.ui.lua").scratch(execute)
end

return M
