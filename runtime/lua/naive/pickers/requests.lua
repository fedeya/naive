local checkouts = require("naive.checkouts")
local questions_ui = require("naive.ui.questions")

return function()
  local setup = checkouts.pending(naive.sessions.list({ active = true })[1])
  if setup then
    return setup.open()
  end
  local pending, dialogs = {}, false
  for _, item in ipairs(naive.requests.list()) do
    if not item.responding then
      pending[#pending + 1] = item
      if questions_ui.handles(item) then
        dialogs = true
      end
    end
  end
  if #pending == 0 then
    return naive.notify("No pending requests")
  end
  if dialogs and #pending == 1 then
    return questions_ui.open(pending[1])
  end

  local choices = {}
  for _, item in ipairs(pending) do
    if questions_ui.handles(item) then
      choices[#choices + 1] = { request = item }
    else
      for _, action in ipairs(item.actions) do
        choices[#choices + 1] = { request = item, action = action }
      end
    end
  end
  naive.ui.select(choices, {
    preset = "wide",
    header = "Pending requests",
    prompt = "Choose a response",
    action = dialogs and "select" or "respond",
    format_item = function(choice)
      local item = choice.request
      if not choice.action then
        return item.title, item.description
      end
      return choice.action.label .. " · " .. item.title, choice.action.detail or item.description
    end,
    preview = function(choice)
      local item = choice.request
      return item.title .. "\n\n" .. item.description
    end,
  }, function(choice)
    if not choice then
      return
    end
    if not choice.action then
      return questions_ui.open(choice.request)
    end
    naive.requests.respond(choice.request, choice.action.id)
  end)
end
