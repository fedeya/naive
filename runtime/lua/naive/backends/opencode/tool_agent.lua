return function(update, title)
  local output = update.rawOutput
  local metadata = type(output) == "table" and output.metadata
  local child = type(metadata) == "table" and metadata.sessionId
  if type(child) == "string" and child:match("^ses_[%w_%-]+$") then
    return { id = child, title = title, provider = "opencode", spawn = true }
  end
end
