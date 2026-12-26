---@param id string
---@return Naive.ItemSnapshot
return function(id)
  return { id = id, kind = "compaction", title = "Context compacted", status = "completed" }
end
