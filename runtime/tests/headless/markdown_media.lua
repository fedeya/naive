local strip = ("▀"):rep(8)
local function reply(text, setup)
  local app = naive.headless.new { width = 80, height = 30 }
  app:open("/work/inline")
  app:lua([[
    naive.g.hide_sidebar = true
    naive.transcript.on_click = function(value) clicked = value end
    naive.transcript.bodies.message = function(item)
      local images = {}
      for offset in table.concat(item.chunks):gmatch("%]%([^%)]+%)()") do
        images[#images+1] = {
          offset = offset-1, value = "open:"..(#images+1),
          thumbnail = { width=2, height=1, columns=1, rows=1, rgba="/wAA/w==" },
        }
      end
      return {format="markdown",images=images,rows=2}
    end
  ]])
  if setup then
    app:lua(setup)
  end
  app:submit("Review")
  app:notify("reply", { session = 1, text = text })
  return app
end

local list = reply("- item 1\n  ![img1](a.png)\n- item 2\n  ![img2](b.png)\n- item 3\n  ![img3](c.png)")
local function opened(i)
  list:lua(("assert(clicked=='open:%d',tostring(clicked)) clicked=nil"):format(i))
end
local screen = list:screen()
local _, total = screen:gsub(strip, "")
assert(total == 6, screen)
for i = 1, 3 do
  local block = "  • item " .. i .. ("\n    " .. strip):rep(2)
  assert(screen:find(block, 1, true), screen)
  list:click(5, 5 + 3 * (i - 1))
  opened(i)
end
list:feed("<Esc><C-k>ggjj<CR>")
opened(1)
list:click(5, 7)
list:lua("assert(not clicked)")
list:feed("ggjjyy")
list:wait(20)
assert(list:inspect().clipboard == "img1", tostring(list:inspect().clipboard))
list:feed("jjgx")
opened(2)
list:feed("jj<CR>")
opened(3)
list:feed("kkgx")
opened(2)
list:feed("gg/img3<CR>gx")
opened(3)
list:feed("ggjVGy")
list:wait(20)
assert(list:inspect().clipboard == "- item 1\nimg1\n- item 2\nimg2\n- item 3\nimg3", tostring(list:inspect().clipboard))

local quote = reply("> before\n> ![shot](a.png)\n> after"):screen()
assert(quote:find("▎ before" .. ("\n  ▎ " .. strip):rep(2) .. "\n  ▎ after", 1, true), quote)
local nested = reply("> [!NOTE]\n> - item\n>   - detail\n>     ![shot](a.png)\n>     after"):screen()
assert(nested:find("◦ detail" .. ("\n  ▎     " .. strip):rep(2) .. "\n  ▎     after", 1, true), nested)
local paragraph = reply(
  "intro\n![chart](chart.png)\noutro",
  [[
  naive.transcript.bodies.message = function()
    return {format="markdown",rows=2,images={{
      url="chart.png",thumbnail={width=2,height=1,columns=1,rows=1,rgba="/wAA/w=="}
    }}}
  end
]]
):screen()
assert(paragraph:find("intro" .. ("\n  " .. strip):rep(2) .. "\n  outro", 1, true), paragraph)
local mixed = reply(
  "- version ![first](a.png) v1\n- **[Watch](v.mp4)**\n\n| Antes | Ahora |\n|---|---|\n| ![Antes](a.jpg) | ![Ahora](b.jpg) |"
):screen()
assert(
  mixed:find(
    "• version first v1" .. ("\n    " .. strip):rep(2) .. "\n  • Watch" .. ("\n    " .. strip):rep(2),
    1,
    true
  ),
  mixed
)
assert(mixed:find("│ " .. strip .. " │ " .. strip .. " │", 1, true), mixed)

local long = reply(
  ("π prose\n\n"):rep(1900) .. "# Hello\n\n```txt\nOriginal\n```\n\nTail",
  [[
  local worker = naive.buffers.markdown
  naive.buffers.markdown = function(opts)
    started = true
    return worker(opts)
  end
  naive.transcript.markdown.heading = function(block)
    assert(block.kind == "heading" and block.source():match("^# Hello"))
    heading = true
  end
  naive.transcript.markdown.code = function(block,ctx)
    assert(started and block.id and block.block and block.kind == "code" and ctx.session == 1)
    assert(block.source():match("Original") and block.end_byte - block.start_byte == #block.source())
    calls = (calls or 0) + 1
    return {id=block.id,lines={{id="custom",text="Override"}}}
  end
]]
)
for _ = 1, 100 do
  if long:screen():find("Tail", 1, true) then
    break
  end
  long:wait(20)
end
local rendered = long:screen()
assert(
  rendered:find("Hello") and rendered:find("Override") and rendered:find("Tail") and not rendered:find("Original"),
  rendered
)
long:lua("assert(heading and calls==1)")

local plugin = naive.headless.new { width = 58, height = 36 }
plugin:open("/work/report")
plugin:feed("<Esc>")
plugin:lua([[
  local ui=naive.ui
  local doc=naive.buffers.get_or_create(naive.resources.create{render=function()end},"report")
  local chart={width=1,height=8,columns=1,rows=1,rgba="/wAA/w=="}
  local spec={id="chart",url="chart.png",width_px=1,height_px=8,max_rows=9}
  local patch=naive.buffers.markdown_blocks("![Report](chart.png)",{prefix="md/",width=58,media={spec}})
  assert(patch.inserted[1].item.kind=="paragraph")
  doc:replace {
    {id="mixed",lines={
      {id="first",text="first"},
      {id="chart",prefix=ui.span("• "),continuation=ui.span("▎ "),
        media={id=7,column=2,width_px=1,height_px=8,max_rows=9,alt="Portrait"}},
      {id="last",text="last"},
    }},
    patch.inserted[1].item,
    {id="pair",markdown_table="| First | Second |\n|---|---|\n| ![One](chart.png) | ![Two](chart.png) |",media={spec}},
  }
  local function decorate(pos,width,cell)
    if not pos.media then return end
    local graphics={}
    for _,slot in ipairs(pos.media) do
      assert(slot.width==2 and slot.height==9 and slot.id==(pos.item=="mixed" and 7 or "chart"))
      assert(pos.item=="pair" and #pos.media==2 or pos.row_index==slot.row)
      local rows=ui.image_rows(chart,slot,cell)
      assert(#rows==9 and rows[slot.row].width==2)
      graphics[#graphics+1]={column=slot.column,pixels=rows[slot.row].pixels}
    end
    return {graphics=graphics}
  end
  ui.root(function() return ui.document{key="report",buffer=doc,decorate=decorate} end)
]])
local report = plugin:screen()
local _, pixels = report:gsub("▀", "")
assert(pixels == 4 * 9 * 2, report)
assert(report:find("first\n• ▀▀" .. ("\n▎ ▀▀"):rep(8) .. "\nlast", 1, true), report)
plugin:feed("ggjjyy")
plugin:lua([[assert(naive.registers.get().text=="last")]])
