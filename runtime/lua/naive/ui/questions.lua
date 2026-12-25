local ui = require("naive.ui")
local M = {}
local drafts = {}

local function track(session, item, state)
  if not drafts[session] then
    drafts[session] = {}
    local stop
    stop = naive.on("session.finish", function(event)
      if event.session.id ~= session then return end
      stop()
      for _, saved in pairs(drafts[session]) do
        if saved.dialog and ui.is_open(saved.dialog) then ui.close() end
      end
      drafts[session] = nil
    end, { desc = "Clear questionnaire drafts" })
  end
  drafts[session][item.id] = state
end

function M.handles(item)
  return item.kind == "question" or item.kind == "approval"
end

---The questions of a request, whether they can be skipped and whether they are
---answered together. A plugin can also offer a single question using ordinary
---request actions.
---@param item Naive.Request
local function pages(item)
  if item.kind == "approval" then
    local title = item.title
    if item.description ~= "" then
      title = title == "Approval" and item.description or title .. " · " .. item.description
    end
    return { { title = title, options = item.actions, approval = true } }
  end
  local data = type(item.data) == "table" and item.data or {}
  if type(data.questions) == "table" and #data.questions > 0 then return data.questions, data.skip, true end
  local page = { title = item.title, options = {} }
  if item.description ~= "" then page.title = page.title .. "\n\n" .. item.description end
  local skip = false
  for _, action in ipairs(item.actions) do
    if action.id == "decline" then skip = true
    elseif action.id == data.text_action then page.write = action.id
    else page.options[#page.options + 1] = action end
  end
  return { page }, skip, false
end

M.pages = pages

---Answer every question in order with an option index, text or false to skip it.
---@param item Naive.Request
---@param values (integer|string|false)[]
function M.respond(item, values)
  local questions, _, batch = pages(item)
  if batch then
    naive.requests.respond(item, "submit", naive.json.encode(values))
  elseif type(values[1]) == "number" then
    naive.requests.respond(item, questions[1].options[values[1]].id)
  elseif values[1] then
    naive.requests.respond(item, questions[1].write, values[1])
  else
    naive.requests.respond(item, "decline")
  end
end

local function draft(session, item)
  local saved = drafts[session] and drafts[session][item.id]
  if saved and saved.turn == item.turn then return saved end
  return { turn = item.turn, index = 1, entries = {} }
end

-- Render the paused page in the chat without taking focus.
function M.current(session, item)
  local questions = pages(item)
  local index = draft(session, item).index
  return questions[index], index, #questions
end

local function progress(index, count, width)
  if count <= 1 or count * 2 + 24 > width then return end
  local dots = { ui.span(" ") }
  for i = 1, count do
    dots[i + 1] = ui.span(i <= index and "● " or "○ ", i <= index and "accent" or "muted")
  end
  return dots
end

-- A command can contain Markdown punctuation. Render it literally on both surfaces.
function M.lines(page, text, width)
  if not page.approval then return ui.markdown(text, width) end
  local literal = text:gsub("%c", function(c)
    if c ~= "\n" and c ~= "\t" then return ("\\x%02x"):format(c:byte()) end
  end)
  local lines = ui.code(literal, "", width)
  for _, line in ipairs(lines) do line.background = nil end
  return lines
end

-- Wrap the complete text, keeping all lines of an option clickable.
local function rows(page, selected, width, available)
  local lines = {}
  local function append(text, prefix, index, detail)
    local indent = string.rep(" ", naive.str.width(prefix))
    local wrapped = M.lines(page, text, math.max(1, width - #indent - 1))
    if #wrapped == 0 then wrapped = { { ui.span(naive.str.truncate(text, width)) } } end
    for i, line in ipairs(wrapped) do
      local active = index and selected == index
      for _, span in ipairs(line) do
        if detail then span.style = "muted" end
        if not index or (active and not detail) then span.bold = true end
      end
      table.insert(line, 1, ui.span(i == 1 and prefix or indent, active and "accent" or "muted", active))
      if active then line.background = "question.choice" end
      lines[#lines + 1] = line
      line.option = index
    end
  end
  append(page.title, "  ")
  if #page.options > 0 and #lines + #page.options < available then lines[#lines + 1] = {} end
  local compact = #lines + #page.options * 2 > available
  for i, option in ipairs(page.options) do
    local prefix = (i == selected and " › " or "   ") .. i .. "  "
    append(option.label, prefix, i)
    if option.detail and (not compact or selected == i) then
      append(option.detail, string.rep(" ", naive.str.width(prefix)), i, true)
    end
  end
  if #lines + 2 <= available then
    table.insert(lines, 1, {})
    lines[#lines + 1] = {}
  end
  return lines
end

---@param item Naive.Request
---@param choice? integer Inline selection.
function M.open(item, choice)
  if choice and item.kind == "approval" then
    return naive.requests.respond(item, item.actions[choice].id)
  end
  local session = item.session or naive.windows.session()
  local state = draft(session, item)
  local questions, skip = pages(item)
  track(session, item, state)

  local function finish()
    local values = {}
    for i = 1, #questions do
      local entry = state.entries[i]
      if entry.skip then values[i] = false
      elseif entry.selected then values[i] = entry.selected
      else values[i] = entry.text end
    end
    state.dialog = nil
    ui.close()
    M.respond(item, values)
  end

  local function show(index, clicked)
    state.index = index
    local page = questions[index]
    local options = page.options
    -- Reopening a permission prompt must require a fresh selection.
    local entry = state.entries[index] or { text = "", selected = #options > 0 and 1 or nil }
    if page.approval then entry = { text = "" } end
    state.entries[index] = entry
    local last = index == #questions
    local function advance(skipped)
      if not skipped and not entry.selected and not entry.text:find("%S") then return end
      entry.skip = skipped
      if last then return finish() end
      show(index + 1)
    end
    if clicked then
      entry.selected = clicked
      return advance(false)
    end

    local offset, follow = 0, entry.selected and entry.selected > 1
    local scroll_step = 3
    local function scroll(step)
      offset = math.max(0, offset + step)
      follow = false
    end
    local function select_option(i)
      entry.selected = i
      follow = true
    end
    local function move(step)
      local count = #options + (page.write and 1 or 0)
      if count == 0 then return end
      if not entry.selected and not page.write then return select_option(step > 0 and 1 or count) end
      local i = ((entry.selected or count) - 1 + step) % count + 1
      select_option(i <= #options and i or nil)
    end
    local function back()
      if index > 1 then show(index - 1) end
    end
    local function confirm() advance(false) end
    local function pause()
      -- Refresh the inline question with the page we just left.
      state.dialog = nil
      naive.try_action(ui.close)
    end
    local insert = {
      ["<C-c>"] = pause,
      ["<S-Tab>"] = back, ["<CR>"] = confirm,
      ["<Up>"] = function() move(-1) end, ["<Down>"] = function() move(1) end,
      ["<Tab>"] = function() if page.write and entry.selected then select_option(nil) else move(1) end end,
      ["<C-b>"] = function() scroll(-scroll_step) end, ["<C-f>"] = function() scroll(scroll_step) end,
    }
    if skip then insert["<C-s>"] = function() advance(true) end end
    local normal = { ["<Esc>"] = pause }
    for key, action in pairs(insert) do normal[key] = action end
    if #options > 0 then
      normal.j, normal.k = normal["<Down>"], normal["<Up>"]
      for i = 1, math.min(9, #options) do normal[tostring(i)] = function() select_option(i) end end
    end

    state.dialog = {
      keys = { i = insert, n = normal }, text = entry.text, mode = page.write and "insert" or "normal",
      on_change = function(text)
        -- A mode change also reports the field's unchanged text.
        if text ~= entry.text then entry.text, entry.selected = text, nil end
      end,
      render = function(ctx)
        local width = math.max(3, math.min(74, ctx.width - 2))
        local inner = width - 2
        -- Frame, navigation and the optional answer field.
        local controls = page.write and 6 or 4
        local available = math.max(1, ctx.height - controls - (ctx.height >= 14 and 2 or 0))
        local lines = rows(page, entry.selected, inner - 2, available)
        local visible = math.min(#lines, available)
        scroll_step = math.min(3, visible)
        local overflow = math.max(0, #lines - visible)
        if follow and entry.selected then
          for i = 1, #lines do
            if lines[i].option == entry.selected then
              local bottom = i
              while lines[bottom + 1] and lines[bottom + 1].option == entry.selected do bottom = bottom + 1 end
              offset = math.min(i - 1, math.max(offset, bottom - visible))
              break
            end
          end
          follow = false
        end
        offset = math.min(offset, overflow)
        local body = ui.column {
          ui.row {
            ui.text("", { width = 1 }),
            ui.text(lines, {
              offset = offset, on_scroll = scroll,
              on_click = function(row)
                local line = lines[row + offset]
                if line and line.option then select_option(line.option) end
              end,
            }),
            ui.text("", { width = 1 }),
          },
        }
        if page.write then
          body[#body + 1] = ui.rule()
          body[#body + 1] = ui.row {
            ui.text({ { ui.span("  ❯ ", entry.selected and "muted" or "accent", true) } }, {
              width = 4, on_click = function() select_option(nil) end,
            }),
            ui.field { placeholder = #options > 0 and "Write your own answer…" or "Type your answer…" },
            height = 1,
          }
        end
        body[#body + 1] = ui.rule()
        local previous = width >= 46 and "  ← Back  ⇧Tab" or " ← Back"
        local next_label = last and " Submit ↵ " or " Next ↵ "
        if page.approval then next_label = " Confirm ↵ " end
        local ready = not page.approval or entry.selected
        local action = { ui.span(next_label, ready and "question.progress" or "muted", true) }
        if ready then action.background = "question.choice" end
        body[#body + 1] = ui.row {
          ui.text(index > 1 and { { ui.span(previous, "muted") } } or "", {
            width = math.min(naive.str.width(previous), math.max(1, inner - #next_label - 1)), on_click = back,
          }),
          ui.text(""),
          ui.text({ action }, { width = naive.str.width(next_label), on_click = confirm }),
          ui.text("", { width = 1 }),
          height = 1,
        }
        local title = #questions == 1 and " Question " or (" Question %d of %d "):format(index, #questions)
        if page.approval then title = " Approval " end
        local footer = ctx.mode == "insert" and " Esc normal " or " Esc close "
        if page.approval and width >= 35 then footer = " j/k select  " .. footer end
        if skip then footer = " Ctrl-s skip  " .. footer end
        if overflow > 0 then
          footer = width >= 47 and " Ctrl-b/f scroll  " .. footer or " Ctrl-b/f scroll "
        end
        -- Keep Next under the mouse while shorter pages come and go.
        local height = visible + controls
        local bottom = math.min(ctx.height - 1, (ctx.height + 16) // 2)
        return {
          width = width, height = height, y = #questions > 1 and math.max(0, bottom - height) or nil,
          view = ui.frame {
            body, title = { ui.span(title, "accent", true) }, status = progress(index, #questions, width), style = "line",
            footer = { ui.span(footer, "muted") },
          },
        }
      end,
    }
    ui.float(state.dialog)
  end
  show(state.index, choice)
end

return M
