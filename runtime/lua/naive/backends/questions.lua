-- Validate the whole batch before asking for the first answer.
local worker = naive --[[@as Naive.Worker]]

local M = {}

local function present(value)
  return type(value) == "string" and value:find("%S") ~= nil
end

---@param questions table?
---@param field "id"|"question" Key used in the provider's answer map.
---@param prefix string
---@return Naive.RequestSpec[]?
function M.build(questions, field, prefix)
  if not worker.json.is_array(questions) or #questions == 0 then return end
  local specs, seen = {}, {}
  for index, question in ipairs(questions) do
    if type(question) ~= "table" or not present(question.question) or question.isSecret == true
        or not present(question[field]) or seen[question[field]] then return end
    local options = question.options
    if options == nil or options == worker.json.null then
      options = {}
    elseif not worker.json.is_array(options) then
      return
    end
    seen[question[field]] = true
    local actions = {}
    for i, option in ipairs(options) do
      if type(option) ~= "table" or not present(option.label) then return end
      actions[i] = {
        id = "option-" .. i, label = option.label,
        detail = present(option.description) and option.description or nil,
      }
    end
    local data = {}
    if #options == 0 or question.isOther ~= false then
      data.text_action = "write"
      actions[#actions + 1] = { id = "write", label = #options == 0 and "Write answer…" or "Other…" }
    end
    actions[#actions + 1] = { id = "decline", label = "Skip" }
    if #questions > 1 then
      data.index, data.total = index, #questions
      if index < #questions then data.next_request = prefix .. ":" .. (index + 1) end
    end
    specs[index] = {
      id = prefix .. ":" .. index, kind = "question", title = question.question, actions = actions,
      data = data,
    }
  end
  return specs
end

---@param question table
---@param action string
---@param text? string
---@return string?
function M.answer(question, action, text)
  if action == "write" and present(text) then return text end
  local index = tonumber(action:match("^option%-(%d+)$"))
  if index then return question.options[index].label end
end

return M
