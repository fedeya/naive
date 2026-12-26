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

-- As in Vim, a named register leaves the clipboard alone.
---@param value {text: string}
---@param name? string
---@param partial? boolean
function M.yanked(value, name, partial)
  if name then
    local suffix = partial and " (visible preview only)" or ""
    return naive.notify(("Yanked %d bytes into %s%s"):format(#value.text, name, suffix))
  end
  M.copy(value.text, partial and "Copied visible preview only" or nil)
end

-- Naive captures the mouse, so the terminal cannot offer its own selection.
naive.group("clipboard", { clear = true }):on("selection.finish", function(event)
  M.copy(event.text)
end, { desc = "Copy text selected with the mouse" })

return M
