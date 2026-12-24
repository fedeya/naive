local modal = require("naive.modal")
modal.operator("m", function(value, name)
  naive.g.snapshot = value
  naive.g.register = name
end)
modal.text.objects.ix = function(text) return text:find("green", 1, true) end
modal.text.motions.z = modal.text.motions.w
naive.keymap.set("n", "<leader>H", function()
  local rows = {"one", "two", "three"}
  local cursor, anchor = 1, nil
  local function read(a, b)
    return { kind = "hunk", text = table.concat(rows, " ", a, b) }
  end
  local hunks = modal.new {
    position = function() return cursor, anchor, #rows end,
    select = function(i, from) cursor, anchor = i, from end,
    read = read, objects = { ih = read },
  }
  naive.ui.float {
    mode = "normal", keys = { n = hunks:keys(naive.ui.close) },
    render = function()
      return {width = 20, height = 3, view = naive.ui.text(rows)}
    end,
  }
end)
