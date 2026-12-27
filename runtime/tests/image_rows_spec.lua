local t = require("test")
local ui = require("naive.ui")
local wide = { width = 1200, height = 300, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }
local square = { width = 400, height = 400, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }

t.it("fits each reader at a fixed width and restores the text aspect", function()
  local function check(cell, height, width)
    local banner = ui.image_rows(wide, 39, 10, cell)
    local icon = ui.image_rows(square, 39, 10, cell)
    t.eq({ 39, height }, { banner[1].width, #banner })
    t.eq({ width, 10 }, { icon[1].width, #icon })
  end
  local normal = { width = 9, height = 18 }
  check(normal, 5, 20)
  check({ width = 10, height = 24 }, 4, 24)
  check(nil, 5, 20)
  check(normal, 5, 20)
end)

t.it("requires two positive integer cell dimensions in the terminal range", function()
  for _, cell in ipairs {
    false,
    {},
    { width = 9 },
    { height = 18 },
    { width = 0, height = 18 },
    { width = 9, height = -1 },
    { width = 9.5, height = 18 },
    { width = 9, height = "18" },
    { width = 65536, height = 18 },
  } do
    local ok = pcall(ui.image_rows, square, 39, 10, cell)
    t.eq(false, ok)
  end
end)
