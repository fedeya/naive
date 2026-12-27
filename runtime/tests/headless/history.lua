local app = naive.headless.new { width = 133, height = 30, backend = "history" }
app:open("/work/demo")
app:lua([[
naive.g.hide_sidebar=true
function read()
 local w=naive.windows.current()
 return naive.ui.document_state("@window:"..w.id..":naive.history")
end
naive.transcript.on_click=function(value) opened=value end
]])
app:submit("Review the changes")
app:notify("tool", { id = "read", title = "Read  cache.rs", text = "needle in a stack" })
app:notify("append", { text = "See [report](https://example.org)." })
app:notify("finish", {})
app:submit("More")
app:notify("append", { text = ("more text\n"):rep(50) .. "live" })
app:feed("<Esc><C-k>G<leader>wv")
app:lua([[naive.windows.resize_cells("right",18)]])
app:feed("gg]iza")
app:lua([[
 assert(read().width==44)
 narrow=read().buffer
 top=read().top
]])
app:feed("vit")
app:lua("assert(read().anchor)")
app:notify("append", { text = " delta" })
app:resize(145, 30)
app:lua([[
 assert(read().anchor and read().top.item==top.item and not read().follow)
]])
app:feed("y")
app:lua(
  [[assert(naive.registers.get().text=="User: Review the changes\n\nAssistant: See [report](https://example.org).",naive.registers.get().text)]]
)
app:resize(133, 30)
app:feed("<C-h>")
app:lua("assert(read().width == 80 and read().follow and read().buffer == narrow)")
assert(app:screen():find("live delta", 1, true))
app:feed("gg")
assert(app:screen():find("▸ Read") and app:screen():find("▾ Read"))
app:feed("/needle<CR>")
app:lua([[assert(read().cursor.item:match("read/body$"))]])
app:feed("?Review<CR>nN")
app:lua([[assert(read().cursor.item=="1/item/0:")]])
local function find(text)
  local y = 0
  for line in (app:screen() .. "\n"):gmatch("(.-)\n") do
    local at = line:find(text, 1, true)
    if at then
      return utf8.len(line:sub(1, at - 1)), y
    end
    y = y + 1
  end
  error(app:screen())
end
app:click(find("report"))
app:lua([[assert(opened=="https://example.org",tostring(opened))]])
local x, y = find("needle")
app:drag(x, y, x + 5, y)
app:wait(20)
assert(app:inspect().clipboard == "needle" and app:inspect().mode == "Normal")
app:feed("Gvit")
app:lua([[saved=naive.registers.get().text]])
app:notify("append", { text = " more" })
app:feed("y<Esc>")
app:lua([[assert(naive.registers.get().text==saved)]])
app:feed("ihello<Esc>")
app:lua([[assert(naive.sessions.draft(1)=="hello")]])
app:feed("u")
app:lua([[assert(naive.sessions.draft(1)=="")]])

app:notify("image", {
  name = "palette.png",
  base64 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAACCAIAAAAW4yFwAAAADUlEQVR4nGP4zwAC/wEIAAH/2ZC7NQAAAABJRU5ErkJggg==",
})
app:feed("<C-k>G")
app:notify("append", { text = "!" })
app:click(find("▀"))
app:lua([[assert(opened:match("^image:"))]])

local wrap = naive.headless.new { width = 50, height = 20, backend = "history" }
wrap:open("/work/wrap")
wrap:lua([[
  naive.g.hide_sidebar = true
  for k,m in pairs {j="row_down",k="row_up",gj="down",gk="up"} do
    naive.keymap.set({"n","x"},k,naive.motions[m])
  end
  function cursor()
    return naive.ui.document_state("@window:"..naive.windows.current().id..":naive.history").cursor
  end
]])
wrap:submit("Wrap")
wrap:notify("append", { text = ("word "):rep(17) .. "end\nnext line" })
wrap:feed("<Esc><C-k>gg}j")
wrap:lua([[assert(cursor().line=="1" and cursor().byte>0)]])
wrap:feed("kgj")
wrap:lua([[assert(cursor().line=="2")]])
wrap:feed("gkvjy")
wrap:lua([[local r=naive.registers.get() assert(r.kind=="character" and not r.text:find("next"))]])
wrap:feed("yj")
wrap:lua([[local r=naive.registers.get() assert(r.kind=="line" and r.text:find("next line"),r.kind)]])

local function shows(text)
  for _ = 1, 200 do
    if wrap:screen():find(text, 1, true) then
      return
    end
    wrap:wait(10)
  end
  error(wrap:screen())
end
wrap:feed("G")
wrap:notify("append", { text = "\n\n" .. (("abc "):rep(255) .. "\n\n"):rep(1026) .. "large tail" })
shows("large tail")
wrap:notify("append", { text = " more" })
wrap:resize(62, 20)
shows("large tail more")

local custom = naive.headless.new { width = 90, height = 20, backend = "history" }
custom:open("/work/links")
custom:lua([[
 naive.g.hide_sidebar=true
 naive.transcript.actions=function(kind,text)
   local first,last=text:find("#%d+")
   if first then return {{first=first,last=last,value=kind..text:sub(first,last)}} end
   return {}
 end
 naive.transcript.on_click=function(value) destination=value end
]])
custom:submit("Review\nsee #42")
custom:notify("append", { text = "Working on #43" })
local function issue(n)
  for x, y, s in custom:cells() do
    if s == "#" then
      n = n - 1
      if n == 0 then
        custom:click(x, y)
        return
      end
    end
  end
  error(custom:screen())
end
issue(1)
custom:lua([[assert(destination=="prompt#42",tostring(destination))]])
custom:notify("append", { text = " now" })
issue(2)
custom:lua([[assert(destination=="message#43",tostring(destination))]])
