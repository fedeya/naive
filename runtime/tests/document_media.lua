local ui = naive.ui
local resource = naive.resources.create { render = function() end }
local b = naive.buffers.get_or_create(resource, "photos")
local photo = { width = 2, height = 1, columns = 2, rows = 1, rgba = "/wAA/wAA//8=" }
local media = { width_px = photo.width, height_px = photo.height, max_rows = 10, alt = "Café 界" }
b:replace {
  { id = "title", lines = { { id = "title", text = "Photos" } } },
  { id = "image", lines = { { id = "photo", media = media } } },
  { id = "after", lines = { { id = "caption", spans = { { text = "After 界" }, { text = " label" } } } } },
}
clicks = {}
naive.keymap.set("n", "<CR>", function(ctx)
  local p = ctx.target
  table.insert(clicks, ctx.mount .. "/" .. p.item .. "/" .. p.line .. "/" .. p.byte)
end, { buffer = b, target = "item" })
local function paint(pos, width, cell)
  if pos.item == "image" then
    assert(pos.line == "photo" and pos.byte == 0)
    return ui.image_rows(photo, width, media.max_rows, cell)[pos.row_index]
  end
end
ui.root(function()
  return ui.row {
    ui.document { key = "a", width = 40, buffer = b, activate_on_click = true, decorate = paint },
    ui.document { key = "b", width = 32, buffer = b, activate_on_click = true, decorate = paint },
  }
end)
