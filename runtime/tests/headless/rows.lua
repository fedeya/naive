local failures = {}
local function case(name, run)
  local app = naive.headless.new { width = 80, height = 10 }
  app:open("/work/alpha")
  app:feed("<Esc>")
  app:lua([[
    ui, log, options = naive.ui, {}, {}
    resource = naive.resources.create { title = "Jobs", render = function() end }
    view = require("naive.ui.rows").view(resource, "jobs", {
      x = { function(row) log[#log + 1] = "x " .. row.id .. " " .. row.text[1].text .. " " .. row.note end, desc = "Mark" },
      s = { "<Cmd>prompt.insert<CR>", desc = "Write" },
    })
    view:map()
    function job(id, label)
      return { id = id, copy = label, note = label, text = { ui.span(label) }, right = { ui.span(label, "muted") },
        on_activate = function() log[#log + 1] = label end }
    end
    jobs = { job("a", "Before"), job("b", "Other"), job("c", "Last") }
    ui.root(function()
      options.key = "jobs"
      return ui.row { view:document(jobs, options), ui.scroll { key = "notes", text = "Notes" } }
    end)
  ]])
  app:feed("<C-h>")
  local ok, err = pcall(run, app)
  if not ok then
    failures[#failures + 1] = name .. ": " .. tostring(err)
  end
end

local function logged(app, expected)
  local got = app:lua("print(table.concat(log, '|'))"):gsub("\n", "")
  assert(got == expected, ("expected %s, got %s"):format(expected, got))
end

local function at(app)
  return (app:lua("print(ui.document_state('jobs').cursor.item)"):gsub("\n", ""))
end

local function act(app)
  app:feed("yy<CR>x")
  return (app:lua("print(naive.registers.get().text .. '|' .. table.concat(log, '|'))"):gsub("\n", ""))
end

case("display spans keep their source through clipping and refresh", function(app)
  app:lua([[
    jobs = { { id = "task", text = { {text="- [x]", display="☑"}, ui.span(" Done") } } }
    ui.root(function()
      return ui.row { ui.row {width=7, view:document(jobs, {key="jobs"})}, ui.scroll {key="notes", text=""} }
    end)
  ]])
  assert(app:screen():find("☑ Done", 1, true), app:screen())
  app:feed("gg0vy")
  app:lua("assert(naive.registers.get().text == '- [x]')")
  app:lua("jobs[1].text[1].display='✓'; ui.redraw()")
  assert(app:screen():find("✓ Done", 1, true), app:screen())
  app:lua("jobs[1].text[1].display='completed'; ui.redraw()")
  assert(app:screen():find("compl…", 1, true), app:screen())
  app:feed("gg0vy")
  app:lua("assert(naive.registers.get().text == '- [x]')")
end)

case("a wide display has one cell left after the label", function(app)
  app:lua([[
    jobs = { { id = "task", text = { ui.span("Task "), { text = "status", display = "界" } } } }
    ui.root(function()
      return ui.row { ui.row {width=7, view:document(jobs, {key="jobs"})}, ui.scroll {key="notes", text=""} }
    end)
  ]])
  assert(app:screen():find("Task …", 1, true), app:screen())
  app:feed("gg$vy")
  app:lua("assert(naive.registers.get().text == 'status')")
  app:lua([[jobs[1].text = { { text = "status", display = "A\tB" } }; ui.redraw()]])
  assert(app:screen():find("A B", 1, true), app:screen())
end)

local MUTATE = [[
  local row = jobs[1]
  row.text[1].text, row.copy, row.note = "After", "After", "After"
  row.right[1].text = "After"
  row.on_activate = function() log[#log + 1] = "After" end
]]

case("rows changed in place act as they are shown", function(app)
  app:lua(MUTATE .. "naive.ui.redraw()")
  local shown = app:screen():match("Before") or app:screen():match("After")
  local acted = act(app)
  assert(acted == ("%s|%s|x a %s %s"):format(shown, shown, shown, shown), shown .. " " .. acted)
  assert(shown == "After", "a redraw publishes them")
end)

for keys, expected in pairs { ["yyx"] = "Before|x a Before Before", ["yy<CR>"] = "Before|Before" } do
  case("rows changed after the frame keep what it shows for " .. keys, function(app)
    app:lua([[
      local list = ui.root()
      ui.root(function(ctx)
        return ui.column { list(ctx), ui.text(function()
          if late then late() late = nil end
          return { { ui.span("Status") } }
        end, { height = 1 }) }
      end)
    ]])
    app:lua("late = function() " .. MUTATE .. " end")
    assert(app:screen():find("Before", 1, true) and not app:screen():find("After", 1, true), app:screen())
    app:feed(keys)
    local acted = app:lua("print(naive.registers.get().text .. '|' .. table.concat(log, '|'))"):gsub("\n", "")
    assert(acted == expected, acted)
    assert(app:lua("=jobs[1].copy") == '"After"')
  end)
end

case("a list keeps the options of its caller", function(app)
  app:lua([[
    presented = 0
    options.on_present = function() presented = presented + 1 end
    options.navigate = { item = "c" }
    ui.redraw()
  ]])
  assert(at(app) == "c" and tonumber(app:lua("=presented")) > 0, at(app))
  app:lua("ui.document_action('jobs', function(ctx) view:jump(ctx, 'b') end)")
  assert(at(app) == "b", at(app))
  app:lua("ui.redraw()")
  assert(at(app) == "b", "a request applies once")
  app:lua("options.navigate = { item = 'a' }; ui.redraw()")
  assert(at(app) == "a", at(app))
  app:lua("assert(options.buffer == nil and options.prepare == nil, 'the options belong to the caller')")
end)

case("a list can take the focus or ignore clicks", function(app)
  app:feed("<C-l>")
  app:click(3, 1)
  logged(app, "Other")
  app:lua("assert(not ui.document_state('jobs').focused)")
  app:lua("options.focus_on_click = true; ui.redraw()")
  app:click(3, 2)
  logged(app, "Other|Last")
  app:lua("assert(ui.document_state('jobs').focused)")
  assert(at(app) == "c")
  app:lua("options.activate_on_click = false; ui.redraw()")
  app:click(3, 0)
  logged(app, "Other|Last")
  assert(at(app) == "a")
end)

case("subtitles share the item, stay out of copies and follow the cursor", function(app)
  app:lua([[
    for i = 1, 4 do table.insert(jobs, 2, job("extra" .. i, "More")) end
    for _, job in ipairs(jobs) do job.subtitle = { ui.span("Build", "muted") } end
    ui.redraw()
  ]])
  app:feed("Gyy")
  assert(at(app) == "c" and app:screen():find("Last[^\n]*\nBuild +Last"), app:screen())
  app:lua("assert(naive.registers.get().text == 'Last')")
  app:feed("k")
  assert(at(app) == "b")
  app:lua("jobs[6].subtitle = nil; ui.redraw()")
  assert(app:screen():find("Other +Other"), app:screen())
  assert(at(app) == "b")
end)

case("subtitle indentation sets its own width without moving the title", function(app)
  app:lua([[
    jobs = { { id = "task", prefix = { ui.span("    ↳ ! ") }, text = { ui.span("Build") },
      subtitle = { ui.span("Release branch") }, subtitle_indent = 2, right = { ui.span("#42") } } }
    ui.root(function()
      return ui.row { ui.row { width = 16, view:document(jobs, { key = "jobs" }) }, ui.scroll { key = "notes", text = "" } }
    end)
  ]])
  assert(app:screen():find("    ↳ ! Build[^\n]*\n  Release … #42"), app:screen())
  app:lua("jobs[1].subtitle_indent = nil; ui.redraw()")
  assert(app:screen():find("    ↳ ! Build[^\n]*\n        Releas…"), app:screen())
end)

case("a narrow list keeps one line and the marks of every row", function(app)
  app:lua([[
    local function row(id, depth, text, trail)
      return { id = id, text = { ui.span(text) }, trail = trail and { ui.span(trail) }, prefix = {
        ui.span("› "), ui.span("  " .. ("  "):rep(depth) .. "↳ "), ui.span("●"), ui.span(" "),
      } }
    end
    jobs = { row("a", 0, "Parser"), row("b", 3, "界界界界"), row("c", 3, "One"), row("d", 6, "Tokens", "  12") }
    columns = 12
    ui.root(function()
      return ui.row { ui.row { width = columns, view:document(jobs, { key = "jobs" }) }, ui.scroll { key = "notes", text = "" } }
    end)
  ]])
  local function lines()
    local out = {}
    for line in app:screen():gmatch("[^\n]+") do
      if line:find("↳", 1, true) then
        out[#out + 1] = line:gsub("%s*│.*", ""):gsub("%s+$", "")
      end
    end
    return table.concat(out, "|")
  end
  assert(app:lua("=ui.document_state('jobs').rows") == "4", app:screen())
  assert(lines() == "›  ↳ ● Par…|›  ↳ ● 界…|›   ↳ ● One|›  ↳ ● Tok…", lines())
  app:lua("columns = 6 ui.redraw()")
  assert(app:lua("=ui.document_state('jobs').rows") == "4", app:screen())
  app:lua("columns = 24 ui.redraw()")
  assert(lines():find("›         ↳ ● 界界界界|", 1, true), lines())
end)

case("a list maps only what it is asked to", function(app)
  app:lua([[
    local plain = require("naive.ui.rows").view(resource, "plain")
    plain:map()
    require("naive.defaults").setup {
      sidebar = function() return plain:document({ job("a", "One") }, { key = "jobs" }) end,
    }
  ]])
  app:feed("<C-h>i")
  app:lua("assert(ui.document_state('jobs').focused)")
  assert(app:inspect().mode == "Normal", "i belongs to the reader")
end)

case("a reader decorator coexists with list details", function(app)
  app:lua([[
    options.decorate = function(pos)
      if pos.item == "a" then
        return { suffix = ui.span(" +owner"), right = ui.span("ok ") }
      end
    end
    ui.redraw()
  ]])
  assert(app:screen():find("^Before %+owner +Before ok Notes"), app:screen())
  app:feed("ggyy")
  app:lua("assert(naive.registers.get().text == 'Before')")
end)

case("a mapping can name a command", function(app)
  app:lua([[
    local root = require("naive.defaults")
    local list = function() return view:document(jobs, { key = "jobs" }) end
    root.setup { sidebar = list }
  ]])
  app:feed("<C-h>s")
  assert(app:inspect().mode == "Insert", app:screen())
end)

assert(#failures == 0, "\n" .. table.concat(failures, "\n"))
