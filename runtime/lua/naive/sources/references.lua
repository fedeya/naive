---@class Naive.ReferenceSource
---@field name string
---@field detail string
---@field enabled? fun(): boolean
---@field items fun(session: Naive.Session, refresh?: fun()): Naive.Completion[], string?, boolean?

-- A family of named references shares one menu for discovery.
return function(name, entries)
  return {
    name = name,
    trigger = "#",
    complete = function(ctx, refresh)
      local items = {}
      local kind, query = ctx.query:match("^([^:]+):(.*)$")
      for _, source in ipairs(entries()) do
        if source.enabled and not source.enabled() then goto continue end
        if not kind and source.name:sub(1, #ctx.query) == ctx.query then
          local label = ctx.trigger .. source.name .. ":"
          items[#items + 1] = { insert = label, label = label, detail = source.detail }
        elseif kind == source.name then
          local session = ctx.session or { cwd = ctx.cwd, root = ctx.cwd, ready = true }
          local rows, hint, pending = source.items(session, refresh)
          local space = ctx.cursor == #ctx.text and " " or ""
          query = query:lower()
          for _, row in ipairs(rows) do
            local key = row.label:lower():gsub("^#", "")
            if key:sub(1, #query) == query or row.detail:lower():find(query, 1, true) then
              local item = { insert = row.text .. space, label = row.label, detail = row.detail }
              if key == query then table.insert(items, 1, item)
              else items[#items + 1] = item end
            end
          end
          if #items == 0 then return {}, hint or "No matching " .. source.detail:lower(), pending end
          return items
        end
        ::continue::
      end
      return items
    end,
  }
end
