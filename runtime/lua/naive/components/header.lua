local ui = require("naive.ui")
local pickers = require("naive.pickers")

local function link(text, style, bold)
  local span = ui.span(text, style, bold)
  span.on_click = pickers.projects
  return span
end

---@param ctx Naive.Context
---@return Naive.Node
return function(ctx)
  return ui.text(function(width)
    local heading
    local panel = naive.panels.current()
    if panel and panel.terminal_id then
      for _, terminal in ipairs(ctx.terminals) do
        if terminal.id == panel.terminal_id then
          heading = terminal.cwd
          break
        end
      end
    end
    heading = (heading or (ctx.session and ctx.session.cwd) or "Home"):gsub("%c", " ")
    local brand = "  naive"
    local brand_width = naive.str.width(brand)
    local prefix = brand_width + 2
    local line = { background = "panel", link(brand, "accent", true) }
    if width > prefix then
      local room = width - prefix
      local shown = naive.str.truncate(heading, room, "start")
      local pad = room - naive.str.width(shown)
      line[#line + 1] = link("  ")
      if shown ~= heading and shown:sub(1, 3) == "…" then
        line[#line + 1] = link("…", "muted")
        if #shown > 3 then
          line[#line + 1] = link(shown:sub(4), "text")
        end
      else
        line[#line + 1] = link(shown, "text")
      end
      if pad > 0 then
        line[#line + 1] = link(string.rep(" ", pad))
      end
    elseif width > brand_width then
      line[#line + 1] = link(string.rep(" ", width - brand_width))
    end
    return { line }
  end, { height = 1 })
end
