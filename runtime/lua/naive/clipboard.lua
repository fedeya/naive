local M = {}

---@param text string
function M.copy(text, message)
  if text == "" then return end
  if pcall(naive.clipboard.write, text) then
    naive.notify(message or "Copied", { kind = "success", duration = 1500 })
  else
    naive.notify("Too long for the clipboard")
  end
end

naive.scope("clipboard.yank", { clear = true, role = "client" }):on(naive.registers.yank, function(event)
  if event.register then
    local suffix = event.partial and " (visible preview only)" or ""
    return naive.notify(("Yanked %d bytes into %s%s"):format(#event.text, event.register, suffix))
  end
  M.copy(event.text, event.partial and "Copied visible preview only" or nil)
end, { desc = "Copy unnamed yanks to the clipboard" })

naive.scope("clipboard", { clear = true, role = "client" }):on(naive.ui.selection, function(event)
  M.copy(event.text)
end, { desc = "Copy text selected with the mouse" })

return M
