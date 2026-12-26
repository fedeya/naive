local objects = require("naive.objects")
local function map(mode, keys, rhs, opts)
  opts = opts or {}
  if mode == "n" then opts.default = true end
  naive.keymap.set(mode, keys, rhs, opts)
end
local windows = naive.windows

local modal = require("naive.modal")
local spec = modal.workspace.spec
-- A selected turn is read-only. Do not fall through to the normal interrupt.
spec.visual.x = "ignore"

-- Conversation copies exclude tool logs and private reasoning. A diff is
-- available separately when the backend supplies an edit body.
local function messages(kind)
  return function(turns)
    local lines = {}
    for _, turn in ipairs(turns) do
      if not kind then lines[#lines + 1] = "User: " .. turn.prompt end
      if kind == "prompt" then lines[#lines + 1] = turn.prompt end
      for _, item in ipairs(turn.items) do
        if item.text and item.text ~= "" then
          if kind == item.kind then
            lines[#lines + 1] = item.text
          elseif not kind and (item.kind == "message" or item.kind == "prompt") then
            local role = item.kind == "message" and "Assistant: " or "User: "
            lines[#lines + 1] = role .. item.text
          end
        end
      end
    end
    return table.concat(lines, "\n\n")
  end
end

objects.object("it", messages(), { desc = "Turn" })
objects.object("is", messages(), { all = true, desc = "Loaded session" })
objects.object("ia", messages("message"), { desc = "Answer" })
objects.object("ip", messages("prompt"), { desc = "Prompt" })
objects.object("id", messages("edit"), { output = true, desc = "Diff" })
spec.read = spec.objects.it
spec.copied = require("naive.clipboard").yanked
modal.text.copied = spec.copied

function spec.put(value, before, count)
  local id = windows.session()
  if id == 0 then return naive.notify("Open a session first") end
  local draft = naive.sessions.draft(id)
  local text = value.text:rep(count, "\n\n")
  if draft ~= "" then
    text = before and text .. "\n\n" .. draft or draft .. "\n\n" .. text
  end
  naive.sessions.set_draft(id, text, { undo = true })
end

map("n", "<leader>yP", function() modal.workspace:feed("P") end, { desc = "Prepend to draft" })
map("n", "<leader>yp", function() modal.workspace:feed("p") end, { desc = "Append to draft" })
