-- The catalog is shared by the client. Each window keeps its own folds.
local ui = require("naive.ui")
local span, width, truncate = ui.span, naive.str.width, naive.str.truncate

local function config(name)
  return ('naive.pack.add(%q)'):format(name)
end

local function heading(plugin, open, pad, cells)
  local state = plugin.enabled and "● Active" or "○ Inactive"
  local name = truncate(plugin.name, math.max(1, cells - width(state) - 4))
  local room = cells - width(name) - width(state) - 2
  local desc = ""
  if room >= 16 and (not open or room >= width(plugin.desc) + 5) then
    desc = "   " .. truncate(plugin.desc, room - 5)
  end
  return {
    span(pad .. (open and "▾ " or "▸ "), "muted"),
    span(name, "text", true), span(desc, "muted"),
    span((" "):rep(math.max(1, room - width(desc)))),
    span(state, plugin.enabled and "accent" or "muted"),
  }
end

local function details(plugin, cells)
  local text = plugin.readme ~= "" and plugin.readme or plugin.desc
  return ui.markdown(text .. "\n\n## Startup · init.lua\n\n```lua\n" .. config(plugin.name) .. "\n```", cells)
end

local function footer(pad, cells, inactive)
  local short = cells < 68
  local line = { span(pad), background = "prompt" }
  local function hint(key, label)
    line[#line + 1] = span(key, "accent", true)
    line[#line + 1] = span(" " .. label .. (short and "  " or "   "), "muted")
  end
  hint("Enter", "fold")
  if inactive then hint("e", short and "enable" or "enable until restart") end
  hint("y", short and "copy" or "copy config")
  hint("q", "close")
  return ui.text({ line }, { key = "help", height = 1 })
end

---@param win Naive.ResourceView
local function render(win)
  local view, plugins = win.state, naive.pack.list()
  local margin = win.width < 44 and 1 or math.max(2, (win.width - 86) // 2)
  local pad, cells = (" "):rep(margin), math.max(1, win.width - 2 * margin)
  if view.width ~= cells then view.width, view.lines = cells, {} end
  view.expanded = view.expanded or {}
  local buf = ui.buffer { expanded = view.expanded, default_open = function() return #plugins == 1 end }
  local count = 0
  for _, plugin in ipairs(plugins) do
    if plugin.enabled then count = count + 1 end
    local name = plugin.name
    buf:fold(name, heading(plugin, buf:open(name), pad, cells), function()
      local inner = math.max(1, cells - 5)
      view.lines[name] = view.lines[name] or details(plugin, inner)
      buf:line("", { id = name .. ":start" })
      for i, line in ipairs(view.lines[name]) do
        local row = { span(pad .. "  │  ", "border"), table.unpack(line) }
        buf:line(row, { id = name .. ":" .. i })
      end
      buf:line("", { id = name .. ":end" })
    end)
  end
  if #plugins == 0 then buf:line(pad .. "No bundled plugins") end
  local function target(item) return item and (item.fold or item.parent) end
  buf:map("e", function(item)
    local name = target(item)
    if name then naive.pack.add(name) end
  end)
  buf:map("y", function(item)
    local name = target(item)
    if name then
      naive.clipboard.write(config(name))
      naive.notify("Copied configuration for " .. name)
    end
  end)
  buf:map("q", function() naive.windows.close(win.id) end)
  local summary = ("%d bundled   %d active"):format(#plugins, count)
  if cells < 32 then summary = ("%d/%d active"):format(count, #plugins) end
  return ui.column {
    ui.text({
      "",
      { span(pad .. "Plugins", "info", true), span((" "):rep(math.max(1, cells - 7 - width(summary))) .. summary, "muted") },
      { span(pad .. ("─"):rep(cells), "border") }, "",
    }, { key = "heading", height = 4 }),
    buf:view {
      key = "plugins", title = "Plugins",
      on_activate = function(item)
        local name = target(item)
        if name then return buf:toggle(name) end
      end,
    },
    footer(pad, cells, count < #plugins),
  }
end

return {
  open = function(uri)
    if uri == "plugins://all" then return { title = "Plugins", render = render } end
  end,
}
