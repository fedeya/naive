local ui = require("naive.ui")
local width = naive.str.width

---@param line Naive.StyledLine
---@param text string
---@param positions? integer[]
---@param bold boolean
local function highlight(line, text, positions, bold)
  if not positions or #positions == 0 then
    if text ~= "" then line[#line + 1] = ui.span(text, "text", bold) end
    return
  end
  local cursor, count = 1, #positions
  local chunks, matched = {}, false
  local function flush()
    if #chunks > 0 then
      line[#line + 1] = ui.span(table.concat(chunks), matched and "picker.match" or "text", matched or bold)
      chunks = {}
    end
  end
  local index = 0
  local function step(char)
    index = index + 1
    local hit = cursor <= count and positions[cursor] == index
    if hit then cursor = cursor + 1 end
    if hit ~= matched then flush() end
    chunks[#chunks + 1], matched = char, hit
  end
  if not text:find("[\128-\255]") or not utf8.len(text) then
    for i = 1, #text do step(text:sub(i, i)) end
  else
    for _, code in utf8.codes(text) do step(utf8.char(code)) end
  end
  flush()
end

---@param complete fun(text: string, refresh: fun()): Naive.Completion[], string?
return function(complete)
  local items, empty, query
  local selected, top = 1, 1
  ---@type Naive.Float
  local spec

  local function refresh()
    if not ui.is_open(spec) then return end
    local previous = items[selected]
    items, empty = complete(query, refresh)
    selected = 1
    for i, item in ipairs(items) do
      if previous and item.text == previous.text or not previous and item.current then selected = i end
    end
    ui.redraw()
  end

  ---@param text string
  local function update(text)
    query = text
    items, empty = complete(text, refresh)
    selected, top = 1, 1
    if text:match("[=%s]$") then
      for i, item in ipairs(items) do
        if item.current then selected = i end
      end
    end
  end

  ---@param step integer
  local function move(step)
    selected = math.max(1, math.min(#items, selected + step))
  end

  ---@param index integer
  ---@param execute boolean
  local function choose(index, execute)
    local item = items[index]
    if not item then return end
    if execute and item.run then
      ui.close()
      item.run()
    else
      spec.text = item.text
      update(item.text)
      ui.float(spec)
    end
  end

  local function next_item() move(1) end
  local function previous_item() move(-1) end
  spec = {
    on_change = update,
    keys = { i = {
      ["<Esc>"] = ui.close, ["<C-c>"] = ui.close,
      ["<Tab>"] = function() choose(selected, false) end,
      ["<CR>"] = function() choose(selected, true) end,
      ["<Down>"] = next_item, ["<C-n>"] = next_item, ["<C-j>"] = next_item,
      ["<Up>"] = previous_item, ["<C-p>"] = previous_item, ["<C-k>"] = previous_item,
    } },
    render = function(ctx)
      local columns = math.max(3, math.min(70, ui.cells(0.8, ctx.width)))
      local roomy = ctx.height >= 20
      local page = math.max(1, math.min(8, ui.cells(0.35, ctx.height), ctx.height - (roomy and 9 or 6), #items))
      top = math.max(1, math.min(top, selected, #items - page + 1), selected - page + 1)
      local last = math.min(#items, top + page - 1)
      local label_width = 0
      for i = top, last do
        label_width = math.max(label_width, width(items[i].label))
      end
      label_width = math.min(label_width, math.max(1, columns - 8))
      ---@type Naive.StyledLine[]
      local rows = {}
      for i = top, last do
        local item = items[i]
        local label = naive.str.truncate(item.label, label_width)
        local shortcut = item.shortcut or ""
        local room = math.max(0, columns - label_width - 8)
        if width(shortcut) + 12 > room then shortcut = "" end
        local detail = naive.str.truncate(item.detail or "", room - (shortcut == "" and 0 or width(shortcut) + 2))
        local row = {
          ui.span(" "),
          ui.span(item.current and "● " or "  ", "info"),
          background = i == selected and "picker.selected" or nil,
        }
        highlight(row, label, item.positions, i == selected)
        row[#row + 1] = ui.span(string.rep(" ", label_width - width(label) + 2))
        row[#row + 1] = ui.span(detail, "muted")
        if shortcut ~= "" then
          local gap = room - width(detail) - width(shortcut)
          row[#row + 1] = ui.span(string.rep(" ", gap) .. shortcut, i == selected and "text" or "muted")
        end
        rows[#rows + 1] = row
      end
      if #rows == 0 then rows[1] = { ui.span("   " .. (empty or "No matches"), "muted") } end
      local action = items[selected] and items[selected].run and "run" or "select"
      return {
        width = columns, height = page + (roomy and 7 or 4), y = math.max(0, ctx.height // 6),
        view = ui.card {
          width = columns, pad = roomy and 1 or 0,
          title = "Commands",
          status = ("%d/%d"):format(math.min(selected, #items), #items),
          hints = { { "Enter", action }, { "Tab", "complete" }, { "Esc", "close" } },
          ui.column {
            ui.row {
              ui.text({ { ui.span(" : ", ctx.mode == "insert" and "accent" or "info", true) } }, { width = 3 }),
              ui.field { placeholder = "Type a command…" },
              height = 1,
            },
            ui.rule(),
            ui.text(rows, {
              on_click = function(row) choose(top + row - 1, true) end,
              on_scroll = move,
            }),
            ui.text("", { height = roomy and 1 or 0 }),
          },
        },
      }
    end,
  }
  update("")
  ui.float(spec)
end
