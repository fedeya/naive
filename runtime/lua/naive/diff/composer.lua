local ui = require("naive.ui")
local tasks = require("naive.task")

local M = {}

---@param snippet? string[]
---@return string
function M.suggestion_block(snippet)
  local lines = {}
  for _, raw in ipairs(snippet or {}) do
    local first = raw:sub(1, 1)
    if first == "+" or first == " " then
      lines[#lines + 1] = raw:sub(2)
    elseif first ~= "-" then
      lines[#lines + 1] = raw
    end
  end
  if #lines == 0 and snippet and #snippet > 0 then
    for _, raw in ipairs(snippet) do
      local first = raw:sub(1, 1)
      lines[#lines + 1] = (first == "-" or first == "+" or first == " ") and raw:sub(2) or raw
    end
  end
  return "```suggestion\n" .. table.concat(lines, "\n") .. "\n```"
end

---@param snippet? string[]
---@param max_lines integer
---@param width integer
---@return Naive.Line[]
local function preview_lines(snippet, max_lines, width)
  local out = {}
  if not snippet or #snippet == 0 or max_lines <= 0 then
    return out
  end
  local limit = math.min(#snippet, max_lines)
  local room = math.max(8, width - 4)
  for i = 1, limit do
    local raw = (snippet[i] or ""):gsub("[%z\1-\31\127]", " ")
    local first = raw:sub(1, 1)
    local bar_style = first == "+" and "success" or (first == "-" and "removed" or "border")
    local code = (first == "+" or first == "-" or first == " ") and raw:sub(2) or raw
    out[#out + 1] = {
      ui.span("▎ ", bar_style),
      ui.span(naive.str.truncate(code, room), "muted"),
    }
  end
  if #snippet > limit then
    out[#out + 1] = {
      ui.span("▎ ", "border"),
      ui.span(("… +%d more"):format(#snippet - limit), "muted"),
    }
  end
  return out
end

---Open a multiline modal composer for an inline diff review comment.
---@param opts {title: string, initial?: string, snippet?: string[], status?: string}
---@return string?
function M.open(opts)
  return tasks.wait(function(done)
    local text = opts.initial or ""
    local spec
    local function submit()
      ui.close()
      done(text)
    end
    local function cancel()
      ui.close()
      done(nil)
    end
    local function insert_suggestion()
      if not opts.snippet or #opts.snippet == 0 then
        return
      end
      local block = M.suggestion_block(opts.snippet)
      local prefix = text ~= "" and (text:gsub("%s+$", "") .. "\n") or ""
      text = prefix .. block
      spec.text = text
      ui.float(spec)
    end

    local keys = {
      ["<CR>"] = submit,
      ["<C-c>"] = cancel,
      ["<Esc>"] = cancel,
      ["<C-s>"] = insert_suggestion,
    }
    local hints = {
      { "Enter", "save" },
      { "Ctrl-n", "newline" },
    }
    if opts.snippet and #opts.snippet > 0 then
      hints[#hints + 1] = { "Ctrl-s", "suggest" }
    end
    hints[#hints + 1] = { "Esc", "cancel" }

    spec = {
      text = text,
      multiline = true,
      keys = { i = keys, n = keys },
      on_change = function(value)
        text = value
      end,
      on_close = function()
        done(nil)
      end,
      render = function(ctx)
        local width = math.max(28, math.min(78, ui.cells(0.68, ctx.width)))
        local max_h = math.max(5, ctx.height - 2)
        local has_snippet = opts.snippet and #opts.snippet > 0 and max_h >= 10
        local max_quote = has_snippet and (max_h >= 14 and 3 or 2) or 0
        local quote = preview_lines(opts.snippet, max_quote, width - 4)
        local field_rows = max_h >= 12 and 4 or (max_h >= 8 and 3 or 2)
        local parts = {}
        local rows = field_rows
        if #quote > 0 then
          parts[#parts + 1] = ui.text(quote, { height = #quote })
          parts[#parts + 1] = ui.rule()
          rows = rows + #quote + 1
        end
        parts[#parts + 1] = ui.field {
          placeholder = "Write review comment…",
          height = field_rows,
        }
        return ui.card.float(ctx, {
          width = width,
          rows = rows,
          title = opts.title,
          status = opts.status,
          inset = true,
          hints = hints,
          #parts > 1 and ui.column(parts) or parts[1],
        })
      end,
    }
    ui.float(spec)
    return function()
      if ui.is_open(spec) then
        ui.close()
      end
    end
  end)
end

return M
