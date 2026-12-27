local app = naive.headless.new { width = 100, height = 24 }
app:open("/work/registers")
app:feed("<Esc>")
app:lua([[
  naive.windows.open(log, { split = "right" })
  function turn(id, tail)
    return ("<turn %s>\nask %s\nanswer %s%s\n</turn>"):format(id, id, id, tail or "")
  end
  function yanked(count, text, name)
    assert(#yanks == count, #yanks .. " yanks")
    local got = naive.registers.get(name)
    assert(got.text == text, got.text)
    if count > 0 and yanks[count].event.register == name then
      assert(yanks[count].event.text == text and yanks[count].value.text == text)
    end
  end
  naive.registers.set { text = "kept" }
]])
local function press(client, keys, failure)
  local ok, err = pcall(client.feed, client, keys)
  assert(ok == not failure and (ok or tostring(err):find(failure, 1, true)), tostring(err))
  if failure then
    client:lua([[naive.notify("Reported")]])
  end
  client:wait(20)
end
local function clipboard(expected)
  assert(app:inspect().clipboard == expected, tostring(app:inspect().clipboard))
end

press(app, "ggyit")
app:lua([[
  yanked(1, turn("10"))
  local event = yanks[1].event
  assert(event.kind == "line" and event.buffer == log and event.session == 1)
  assert(event.partial == false and event.register == nil)
  assert(seen.first.item == "10" and seen.last.line == "2" and seen.shape == "line")
  assert(#seen.lines == 2 and seen.lines[2].text == "answer 10" and seen.revision == log.revision)
]])
clipboard("<turn 10>\nask 10\nanswer 10\n</turn>")

press(app, "ggvit")
app:lua([[
  turns["12"].lines[2] = "answer 12 streaming"
  update("12")
]])
press(app, "y")
app:lua([[yanked(2, turn("10")); assert(exports == 2)]])

press(app, "ggvito")
app:lua([[turns["12"].lines[3] = "more"; update("12")]])
app:resize(70, 20)
app:resize(100, 24)
press(app, '"ay')
app:lua([[yanked(3, turn("10"), "a"); naive.registers.set { text = "kept" }]])
clipboard("<turn 10>\nask 10\nanswer 10\n</turn>")

local function cancelled(setup, restore, failure)
  press(app, "ggvit")
  app:lua(setup)
  app:lua("before = exports")
  press(app, "y", failure)
  app:lua([[yanked(3, "kept"); assert(naive.registers.get("a").text == turn("10"))]])
  clipboard("<turn 10>\nask 10\nanswer 10\n</turn>")
  press(app, "<Esc>")
  if restore then
    app:lua(restore)
  end
end
cancelled([[turns["10"].version = 2]], [[assert(exports == before)]])
cancelled([[turns["10"].public = false]], [[assert(exports == before); turns["10"].public = true]])
cancelled([[turns["10"].style = "muted"; update("10")]], [[assert(exports == before)]])
cancelled([[turns["10"].foldable = false; update("10")]], [[assert(exports == before)]])
cancelled([[turns["10"].lines[2] = "changed"; update("10")]], [[turns["10"].lines[2] = "answer 10"; update("10")]])
cancelled([[broken = "nil"]])
cancelled([[broken = "error"]], nil, "export failed")
cancelled([[broken = "patch"]], [[broken = nil]])
for _, failure in ipairs { "nil", "error", "patch" } do
  app:lua(("broken = %q"):format(failure))
  press(app, "ggyit", failure == "error" and "export failed" or nil)
  app:lua([[yanked(3, "kept"); broken = nil]])
end
press(app, "gg")
app:lua([[turns["10"].public = false]])
press(app, "yitQQ")
app:lua([[yanked(3, "kept"); assert(not operated); turns["10"].public = true]])
press(app, "QQ")
app:lua([[assert(operated == turn("10")); yanked(3, "kept")]])

press(app, "ggjjvitjy")
app:lua([[yanked(4, "ask 11\nanswer 11\nask 12")]])
press(app, "ggjjvitjky")
app:lua([[yanked(5, "ask 11\nanswer 11")]])
press(app, "ggjjvithy")
app:lua([[yanked(6, "ask 11\nanswer 11")]])
press(app, "ggjjvitipy")
app:lua([[yanked(7, "ask 11\nanswer 11")]])
press(app, "ggSy")
app:lua([[yanked(8, "selected ask 10\nanswer 10")]])
press(app, "ggvitT<Esc>")
app:lua([[assert(picked == turn("10")); turns["10"].version = 3]])
press(app, "ggvit")
app:lua([[turns["10"].version = 4]])
press(app, "T<Esc>")
app:lua([[assert(picked == nil); yanked(8, "selected ask 10\nanswer 10")]])

app:lua([[
  naive.registers.set({ text = "from plugin", kind = "line", tag = 7 }, "b")
  local value = naive.registers.get("b")
  assert(value.tag == 7 and naive.registers.get().text == "from plugin")
  value.text = "changed"
  assert(naive.registers.get("b").text == "from plugin")
  assert(naive.modal.get("b").text == "from plugin")
  naive.modal.yank({ kind = "line", text = "legacy" }, "c")
  assert(naive.registers.get("c").text == "legacy" and naive.registers.get().text == "legacy")
  assert(naive.registers.get("z") == nil)
  for _, bad in ipairs { {}, { text = 1 }, { text = "x", kind = 2 } } do
    assert(not pcall(naive.registers.set, bad))
  end
  assert(not pcall(naive.registers.set, { text = "x" }, "ab"))
]])
for _, keys in ipairs { [["bp]], [["bP]], "p", "3P", [["zp]], "vp<Esc>" } do
  press(app, keys)
  app:lua([[assert(naive.sessions.draft(1) == "", naive.sessions.draft(1))]])
end
assert(not app:screen():find("Empty register", 1, true), app:screen())
app:lua([[
  naive.group("put", { clear = true }):on("put", function(event)
    if not event.value then
      naive.notify("Empty register")
    end
    local put = require("naive.defaults.registers").put
    if not event.value or not put(event.value, event.before, event.count) then
      event.cancelled = true
    end
  end)
]])
press(app, [["bp]])
app:lua([[assert(naive.sessions.draft(1) == "from plugin")]])
press(app, [["c2P]])
app:lua([[assert(naive.sessions.draft(1) == "legacy\n\nlegacy\n\nfrom plugin")]])
press(app, [["zp]])
assert(app:screen():find("Empty register", 1, true), app:screen())
app:lua([[
  naive.group("put", { clear = true }):on("put", function(event) puts[#puts + 1] = event end)
]])
press(app, [["b3P]])
app:lua([[
  local event = puts[1]
  assert(#puts == 1 and event.value.text == "from plugin" and event.register == "b")
  assert(event.before and event.count == 3 and event.buffer == log and event.session == 1)
  assert(naive.sessions.draft(1) == "legacy\n\nlegacy\n\nfrom plugin")
  naive.group("clipboard.yank", { clear = true })
]])
press(app, "ggyiw")
app:lua([[yanked(9, "ask")]])
clipboard("selected ask 10\nanswer 10")
app:lua("yanks = {}")
press(app, "ggyie")
app:lua([[yanked(1, "2:ask 10\nanswer 10")]])
press(app, "ggyic")
app:lua([[yanked(2, "2:ask 10\nanswer 10\n")]])
press(app, "ggvit/answer 11<Esc>y")
app:lua([[yanked(3, turn("10"))]])
press(app, "ggvit/answer 11<CR>y")
app:lua([[yanked(4, "ask 10\nanswer 10\nask 11\nanswer 11")]])

local draft = naive.headless.new { width = 90, height = 20 }
draft:open("/work/draft")
press(draft, "ione two<Esc>0yiw")
draft:lua([[
  assert(#yanks == 1 and yanks[1].event.text == "one" and yanks[1].event.kind == "character")
  assert(yanks[1].event.session == 1 and not yanks[1].event.buffer and yanks[1].event.partial == false)
]])
assert(draft:inspect().clipboard == "one")
press(draft, '"dyw"_dw')
draft:lua([[assert(#yanks == 2 and yanks[2].event.register == "d" and yanks[2].value.text == "one ")]])
draft:lua([[
  naive.keymap.set({ "x", "o" }, "ir", function(ctx)
    ok = pcall(ctx.range, ctx, 1, 2, "character", "inclusive", { export = function() end })
    return ctx:no_target()
  end)
]])
press(draft, "yir")
draft:lua([[assert(ok == false and #yanks == 2)]])

local chat = naive.headless.new { width = 100, height = 24 }
chat:lua([[
  require("naive.components.conversation"):before("queued", "transcript", function(ctx)
    return ctx.window:view()
  end)
]])
chat:open("/work/chat")
chat:submit("Question")
chat:notify("reply", { session = 1, text = "Answer" })
press(chat, '<Esc><C-k>"eyia')
chat:lua([[
  local event = yanks[1].event
  assert(#yanks == 1 and event.text == "Answer" and event.kind == "ia" and event.register == "e")
  assert(event.session == 1 and event.uuid and event.first == 1 and event.partial == false)
  assert(yanks[1].value.text == "Answer")
]])
assert(chat:screen():find("Yanked 6 bytes into e", 1, true), chat:screen())

local drag = naive.headless.new { width = 60, height = 12 }
drag:open("/work/drag")
drag:feed("<Esc>")
drag:lua([[
  naive.ui.root(function() return naive.ui.document { key = "report", buffer = log } end)
]])
press(drag, "ggvit")
drag:lua([[assert(naive.ui.selection().anchor and exports == 0)]])
drag:drag(0, 0, 2, 0)
drag:wait(20)
assert(drag:inspect().clipboard == "ask", tostring(drag:inspect().clipboard))
drag:lua([[
  local event = yanks[1].event
  assert(#yanks == 1 and event.buffer == log and event.kind == "character")
  assert(event.text == "ask" and yanks[1].value.text == "ask" and exports == 0)
  assert(not naive.ui.selection().anchor)
]])
press(drag, '0v2l"ay')
drag:lua([[assert(#yanks == 2 and naive.registers.get("a").text == "ask" and exports == 0)]])
