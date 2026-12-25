-- A provider receives the whole questionnaire in one response.
local json = naive.json
local M = {}

local function present(value)
  return type(value) == "string" and value:find("%S") ~= nil
end

local function writable(question)
  return not json.is_array(question.options) or #question.options == 0 or question.isOther ~= false
end

---@param questions table?
---@param field "id"|"question" Key used in the provider's answer map.
---@param id string
---@return Naive.RequestSpec?
function M.build(questions, field, id)
  if not json.is_array(questions) or #questions == 0 then return end
  local pages, seen = {}, {}
  for index, question in ipairs(questions) do
    if type(question) ~= "table" or not present(question.question) or question.isSecret == true
        or not present(question[field]) or seen[question[field]] then return end
    seen[question[field]] = true
    local options = question.options
    if options == nil or options == json.null then
      options = {}
    elseif not json.is_array(options) then
      return
    end
    local choices = {}
    for i, option in ipairs(options) do
      if type(option) ~= "table" or not present(option.label) then return end
      choices[i] = { label = option.label, detail = present(option.description) and option.description or nil }
    end
    pages[index] = { title = question.question, options = choices, write = writable(question) }
  end
  return {
    id = id, kind = "question", title = pages[1].title,
    data = { questions = pages, skip = field == "id" },
    actions = { { id = "submit", label = "Submit" }, { id = "decline", label = "Cancel" } },
  }
end

-- Validate against the provider's original options, never the UI's labels.
function M.answers(questions, field, action, text)
  if action ~= "submit" or not text then return end
  local values = json.decode(text)
  if not json.is_array(values) or #values ~= #questions then return end
  local answers = {}
  for i, question in ipairs(questions) do
    local value = values[i]
    if type(value) == "number" and json.is_array(question.options) and question.options[value] then
      value = question.options[value].label
    elseif value == false and field == "id" then
      value = nil
    elseif not present(value) or not writable(question) then
      return
    end
    if value then answers[question[field]] = field == "id" and { answers = { value } } or value end
  end
  return answers
end

return M
