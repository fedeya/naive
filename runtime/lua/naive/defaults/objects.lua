local objects = require("naive.objects")
local function map(mode, keys, rhs, opts)
  opts = opts or {}
  if mode == "n" then opts.default = true end
  naive.keymap.set(mode, keys, rhs, opts)
end

local modal = require("naive.modal")
local registers = require("naive.defaults.registers")
local spec = modal.workspace.spec
spec.visual.x = "ignore"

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
spec.put, spec.copied = registers.put, registers.yanked
modal.text.copied = spec.copied

map("n", "<leader>yP", function() modal.workspace:feed("P") end, { desc = "Prepend to draft" })
map("n", "<leader>yp", function() modal.workspace:feed("p") end, { desc = "Append to draft" })
