local ui = require("naive.ui")

local buffer, columns, height
local function init()
  local welcome = naive.resources.create {
    title = "Welcome",
    render = function(win)
      return ui.document { key = "welcome", buffer = win.primary }
    end,
  }
  buffer = naive.buffers.get_or_create(welcome, "welcome")
end

---@param ctx Naive.Context
---@param render? Naive.WindowRenderer
---@return Naive.Node
return function(ctx, render)
  if not ctx.session then
    if not buffer then
      init()
    end
    local function prepare(widths, _, readers)
      if columns == widths[1] and height == readers[1].height then
        return
      end
      if buffer.revision == 0 then
        local function open()
          require("naive.pickers").new_session()
        end
        for _, key in ipairs { "<CR>", "i" } do
          naive.keymap.set("n", key, open, { buffer = buffer, target = "item" })
        end
      end
      local lines, width = {}, widths[1]
      local function pad(rows)
        for i = #lines + 1, rows do
          lines[i] = { id = tostring(i), text = "" }
        end
      end
      pad((readers[1].height - 2) // 2)
      local function center(text, style)
        local pad = string.rep(" ", math.max(0, (width - #text) // 2))
        lines[#lines + 1] = { id = style, spans = { ui.span(pad .. text, style) } }
      end
      center("the terminal is dead.", "muted")
      center("yet here you are.", "accent")
      pad(readers[1].height)
      buffer:replace { { id = "welcome", lines = lines } }
      columns, height = width, readers[1].height
    end
    return ui.document {
      key = "welcome",
      background = "base",
      buffer = buffer,
      prepare = prepare,
      activate_on_click = true,
    }
  end
  local key, resource = naive.tabs.workspace(ctx)
  return ui.windows { key = key, resource = resource, reveal = ctx.reveal_conversation, render = render }
end
