local ui = require("naive.ui")
local span, width, truncate = ui.span, naive.str.width, naive.str.truncate

local function config(module)
  return ('naive.pack.add(%q)'):format(module)
end

local function heading(plugin, open, cells)
  local state = plugin.enabled and "● Active" or "○ Inactive"
  local name = truncate(plugin.name, math.max(1, cells - width(state) - 4))
  local room = cells - width(name) - width(state) - 2
  local desc = room >= 20 and not open and "   " .. truncate(plugin.desc, room - 5) or ""
  return {
    span(open and "▾ " or "▸ ", "muted"), span(name, "text", true), span(desc, "muted"),
    span((" "):rep(math.max(1, room - width(desc)))),
    span(state, plugin.enabled and "accent" or "muted"),
  }
end

-- Align short lists of commands when they fit. Keep the Markdown wrapping
-- and bullets on narrower screens.
local function align_commands(lines, cells)
  local commands, left, right = {}, 0, 0
  for _, line in ipairs(lines) do
    if #line == 3 and line[1].text == "• " and line[2].style == "markdown.code"
        and line[2].text:sub(1, 1) == ":" then
      left = math.max(left, width(line[2].text))
      right = math.max(right, width(line[3].text))
      commands[#commands + 1] = line
    end
  end
  if left + 2 + right > cells then return end
  for _, line in ipairs(commands) do
    line[1], line[2] = line[2], span((" "):rep(left + 2 - width(line[2].text)))
  end
end

local function details(plugin, cells)
  local text = plugin.readme ~= "" and plugin.readme or plugin.desc
  local lines = ui.markdown(text, cells, { styles = { text = "muted", ["markdown.heading"] = "text" } })
  -- The plugin name already heads the expanded section.
  local title = lines[1]
  if title and title.heading == 1 and #title == 1 and title[1].text:lower() == plugin.name:lower() then
    table.remove(lines, 1)
  end
  align_commands(lines, cells)
  if #lines > 0 then lines[#lines + 1] = {} end
  lines[#lines + 1] = { span("Configuration", "text", true), span("  init.lua", "muted") }
  for _, line in ipairs(naive.syntax.highlight(config(plugin.module), "lua", cells)) do
    lines[#lines + 1] = line
  end
  return lines
end

local function header(cells, count, active)
  local summary = cells < 32 and ("%d/%d active"):format(active, count)
    or ("%d bundled   %d active"):format(count, active)
  return {
    span("Plugins", "text", true),
    span((" "):rep(math.max(1, cells - 7 - width(summary))) .. summary, "muted"),
  }
end

local function footer(cells, plugin, copied)
  if not plugin then return { span("Esc close", "muted") } end
  local line, used = {}, 0
  local function hint(key, label)
    local gap = used == 0 and 0 or cells < 60 and 2 or 4
    if key == "q" then gap = math.max(gap, cells - used - 7) end
    line[#line + 1] = span((" "):rep(gap) .. key, "accent", true)
    line[#line + 1] = span(" " .. label, "muted")
    used = used + gap + #key + 1 + #label
  end
  if cells >= 40 or plugin.enabled and cells >= 30 then hint("Enter", "fold") end
  if not plugin.enabled then hint("e", cells >= 68 and "enable until restart" or "enable") end
  hint("y", copied and "copied" or cells >= 52 and "copy config" or "copy")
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
    expanded[row.plugin.module] = not expanded[row.plugin.module]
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
      if rows[cursor] then naive.pack.enable(rows[cursor].plugin.module) end
    end,
    y = function()
      if not rows[cursor] then return end
      naive.clipboard.write(config(rows[cursor].plugin.module))
      copied = true
    end,
  }

  ui.float {
    mode = "normal", keys = { n = keys },
    render = function(ctx)
      local columns = math.max(1, math.min(78, ctx.width - (ctx.width >= 60 and 8 or 2)))
      local margin = columns >= 60 and 4 or 2
      local cells = math.max(1, columns - 2 * margin)
      local roomy = ctx.height >= 22
      local plugins, count = naive.pack.list(), 0
      local selected = rows[cursor]
      if last_width ~= cells then cache, last_width = {}, cells end
      rows = {}
      for _, plugin in ipairs(plugins) do
        if plugin.enabled then count = count + 1 end
        local module, header = plugin.module, #rows + 1
        if expanded[module] == nil then expanded[module] = #plugins == 1 end
        local function add(line)
          rows[#rows + 1] = { plugin = plugin, header = header, line = line }
        end
        add(heading(plugin, expanded[module], cells))
        if expanded[module] then
          cache[module] = cache[module] or details(plugin, math.max(1, cells - 2))
          add({})
          for _, line in ipairs(cache[module]) do
            add({ span("  "), table.unpack(line) })
          end
          if plugin ~= plugins[#plugins] then add({}) end
        end
        -- Reflowing an earlier README must not move the cursor to another plugin.
        if selected and selected.plugin.module == module then
          cursor = math.min(#rows, header + cursor - selected.header)
        end
      end

      local bar_height = roomy and 3 or 2
      page = math.max(1, math.min(#rows, ctx.height - 2 * bar_height - 2))
      top = math.max(1, cursor - page + 1, math.min(top, cursor, #rows - page + 1))
      local pad = (" "):rep(margin)
      local lines = {}
      for i = top, math.min(#rows, top + page - 1) do
        local marker = pad
        if i == cursor then
          if rows[i].header == i then
            rows[i].line[1].style = "accent"
          else
            marker = (" "):rep(margin - 2) .. "› "
          end
        end
        lines[#lines + 1] = { span(marker, "muted"), table.unpack(rows[i].line) }
      end
      if #rows == 0 then lines[1] = { span(pad .. "No bundled plugins", "muted") } end
      local title = { span(pad), table.unpack(header(cells, #plugins, count)) }
      local hints = { span(pad), table.unpack(footer(cells, rows[cursor] and rows[cursor].plugin, copied)) }
      return {
        width = columns, height = page + 2 * bar_height,
        view = ui.column {
          ui.text(roomy and { "", title, "" } or { title, "" }, { height = bar_height }),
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
          ui.text({ "", hints }, { height = bar_height }),
        },
      }
    end,
  }
end
