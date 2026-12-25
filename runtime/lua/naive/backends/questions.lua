-- Validate the whole batch before asking for the first answer.
local worker = naive --[[@as Naive.Worker]]

local function present(value)
  return type(value) == "string" and value:find("%S") ~= nil
end

---@param questions table?
---@param field "id"|"question" Key used in the provider's answer map.
---@param prefix string
---@return Naive.RequestSpec[]?
return function(questions, field, prefix)
  if not worker.json.is_array(questions) or #questions == 0 then return end
  local specs, seen = {}, {}
  for index, question in ipairs(questions) do
    if type(question) ~= "table" or not present(question.question) or question.isSecret == true
        or not present(question[field]) or seen[question[field]]
        or not worker.json.is_array(question.options) or #question.options == 0 then return end
    seen[question[field]] = true
    local actions = {}
    for i, option in ipairs(question.options) do
      if type(option) ~= "table" or not present(option.label) then return end
      actions[i] = {
        id = "option-" .. i, label = option.label,
        detail = present(option.description) and option.description or nil,
      }
    end
    actions[#actions + 1] = { id = "decline", label = "Skip" }
    specs[index] = {
      id = prefix .. ":" .. index, kind = "question", title = question.question, actions = actions,
      data = #questions > 1 and {
        index = index, total = #questions,
        next_request = index < #questions and prefix .. ":" .. (index + 1) or nil,
      } or nil,
    }
  end
  return specs
end
