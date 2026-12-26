-- Share the same item identity between live events and restored history.
---@param id string
---@return Naive.ItemSnapshot
return function(id)
  return { id = id, kind = "compaction", title = "Context compacted", status = "completed" }
end
