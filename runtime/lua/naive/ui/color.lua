local M = {}

function M.rgb(hex)
  assert(type(hex) == "string" and hex:match("^#%x%x%x%x%x%x$"), "Expected #RRGGBB, got " .. tostring(hex))
  return tonumber(hex:sub(2, 3), 16), tonumber(hex:sub(4, 5), 16), tonumber(hex:sub(6), 16)
end

function M.blend(fg, bg, amount)
  assert(amount >= 0 and amount <= 1, "blend amount must be between zero and one")
  local r, g, b = M.rgb(fg)
  local x, y, z = M.rgb(bg)
  local function mix(a, v) return math.floor(a * amount + v * (1 - amount) + 0.5) end
  return ("#%02x%02x%02x"):format(mix(r, x), mix(g, y), mix(b, z))
end

function M.lighten(hex, amount) return M.blend("#ffffff", hex, amount) end
function M.darken(hex, amount) return M.blend("#000000", hex, amount) end

return M
