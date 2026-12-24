-- Only a headless controller can create clients. UI plugins run inside the
-- client and cannot recursively construct another workspace.
return function(create)
  local M = {}
  function M.new(opts)
    opts = opts or {}
    return create({
      width = opts.width or 100, height = opts.height or 30,
      cwd = opts.cwd or "/work", projects = opts.projects or {},
      backend = opts.backend or "naive.preview.backend",
    })
  end
  return M
end
