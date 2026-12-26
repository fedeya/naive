local ui = require("naive.ui")
local span, width, truncate = ui.span, naive.str.width, naive.str.truncate

local function config(name)
  return ('naive.pack.add(%q)'):format(name)
end

local function heading(plugin, open, cells)
  local state = plugin.enabled and "● Active" or "○ Inactive"
  local name = truncate(plugin.name, math.max(1, cells - width(state) - 4))
  local room = cells - width(name) - width(state) - 2
  local desc = ""
  if room >= 16 and (not open or room >= width(plugin.desc) + 5) then
    desc = "   " .. truncate(plugin.desc, room - 5)
  end
  return {
    span(open and " ▾ " or " ▸ ", "muted"),
    span(name, "text", true), span(desc, "muted"),
    span((" "):rep(math.max(1, room - width(desc)))),
    span(state, plugin.enabled and "accent" or "muted"),
  }
end

local function details(plugin, cells)
  local text = plugin.readme ~= "" and plugin.readme or plugin.desc
  return ui.markdown(text .. "\n\n## Startup · init.lua\n\n```lua\n" .. config(plugin.name) .. "\n```", cells)
end

local function footer(cells, plugin, copied)
  if not plugin then return " Esc close " end
  local short = cells < 68
  local line = {}
  local function hint(key, label)
    line[#line + 1] = span(" " .. key, "accent", true)
    line[#line + 1] = span(" " .. label .. (short and " " or "  "), "muted")
  end
  if cells >= 40 or plugin.enabled and cells >= 30 then hint("Enter", "fold") end
  if not plugin.enabled then hint("e", short and "enable" or "enable until restart") end
  hint("y", copied and "copied" or short and "copy" or "copy config")
  if cells >= 28 then hint("q", "close") end
  return line
end

return function()
  local expanded, cache, rows = {}, {}, {}
  local cursor, top, page, last_width, copied = 1, 1, 1
  local function move(step)
    cursor = math.max(1, math.min(#rows, cursor + step))
    copied = false
  end
  local function toggle()
    local row = rows[cursor]
    if not row then return end
    cursor, copied = row.header, false
    expanded[row.plugin.name] = not expanded[row.plugin.name]
  end
  local function down() move(1) end
  local function up() move(-1) end
  local keys = {
    q = ui.close, ["<Esc>"] = ui.close, ["<CR>"] = toggle,
    j = down, k = up, ["<Down>"] = down, ["<Up>"] = up,
    gg = function() move(-#rows) end, G = function() move(#rows) end,
    ["<C-d>"] = function() move(math.max(1, page // 2)) end,
    ["<C-u>"] = function() move(-math.max(1, page // 2)) end,
    e = function()
      if rows[cursor] then naive.pack.add(rows[cursor].plugin.name) end
    end,
    y = function()
      if not rows[cursor] then return end
      naive.clipboard.write(config(rows[cursor].plugin.name))
      copied = true
    end,
  }

  ui.float {
    mode = "normal", keys = { n = keys },
    render = function(ctx)
      local columns = math.max(1, math.min(90, ctx.width - (ctx.width >= 48 and 6 or 2)))
      local cells = math.max(1, columns - 4)
      local plugins, count = naive.pack.list(), 0
      local selected = rows[cursor]
      if last_width ~= cells then cache, last_width = {}, cells end
      rows = {}
      for _, plugin in ipairs(plugins) do
        if plugin.enabled then count = count + 1 end
        local name, header = plugin.name, #rows + 1
        if expanded[name] == nil then expanded[name] = #plugins == 1 end
        local function add(line)
          rows[#rows + 1] = { plugin = plugin, header = header, line = line }
        end
        add(heading(plugin, expanded[name], cells))
        if expanded[name] then
          cache[name] = cache[name] or details(plugin, math.max(1, cells - 5))
          add({})
          for _, line in ipairs(cache[name]) do
            add({ span("   │  ", "border"), table.unpack(line) })
          end
          add({})
        end
        -- Reflowing an earlier README must not move the cursor to another plugin.
        if selected and selected.plugin.name == name then
          cursor = math.min(#rows, header + cursor - selected.header)
        end
      end

      page = math.max(1, math.min(#rows, ctx.height - 4))
      top = math.max(1, cursor - page + 1, math.min(top, cursor, #rows - page + 1))
      local lines = {}
      for i = top, math.min(#rows, top + page - 1) do
        local line = rows[i].line
        if i == cursor then line.background = "selected" end
        lines[#lines + 1] = line
      end
      if #rows == 0 then lines[1] = { span(" No bundled plugins", "muted") } end
      local summary = cells < 36 and ("%d/%d active"):format(count, #plugins)
        or ("%d bundled   %d active"):format(#plugins, count)
      return {
        width = columns, height = page + 2,
        view = ui.frame {
          title = { span(" Plugins ", "info", true) }, status = { span(" " .. summary .. " ", "muted") },
          style = "accent", footer = footer(cells, rows[cursor] and rows[cursor].plugin, copied),
          ui.text(lines, {
            on_scroll = function(step)
              top = math.max(1, math.min(#rows - page + 1, top + step))
              move(step)
            end,
            on_click = function(row)
              local index = top + row - 1
              if not rows[index] then return end
              cursor, copied = index, false
              if rows[index].header == index then toggle() end
            end,
          }),
        },
      }
    end,
  }
end
