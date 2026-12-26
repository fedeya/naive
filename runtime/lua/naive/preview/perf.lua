-- The first paint seeds the same differential painter used by attached clients.
-- Keep this action sequence ephemeral so a second run starts in the same place.
local M = {}

function M.options(args, parse)
  local opts = { count = 60, budget = 1000 / 60, native = true }
  while #args > 0 do
    local name = table.remove(args, 1)
    if name == "--text" then
      opts.native = false
    elseif name == "--count" then
      opts.count = tonumber(table.remove(args, 1) or "")
      assert(math.type(opts.count) == "integer" and opts.count > 0 and opts.count <= 10000,
        "expected --count between 1 and 10000")
    elseif name == "--budget" then
      opts.budget = tonumber(table.remove(args, 1) or "")
      assert(opts.budget and opts.budget > 0 and opts.budget < math.huge, "expected a positive budget in ms")
    else
      opts.action, opts.args = name, parse(name, args)[name]
      break
    end
  end
  return opts
end

local function center(frame)
  for _, w in ipairs(frame.windows) do
    if type(w.resource) == "table" and w.resource.kind == "conversation" and w.resource.session == frame.session then
      local x, y, width, height = table.unpack(w.bounds)
      return x + width // 2, y + height // 2
    end
  end
  error("Open a conversation or specify an action to measure")
end

function M.run(app, opts, actions)
  local samples, times = {}, {}
  local bytes, changed, slow, images, backend = 0, 0, 0, 0, 0
  local name, args = opts.action or "scroll", opts.args
  if not args then
    local x, y = center(app:inspect())
    args = { x = x, y = y }
  end
  app:begin_frame(opts.native)
  local _, initial = app:end_frame()
  for i = 1, opts.count do
    if not opts.action then args.direction = i <= (opts.count + 1) // 2 and "up" or "down" end
    app:begin_frame()
    actions[name].run(app, args)
    local ms, size, input, work, visible = app:end_frame()
    samples[i] = { ms = ms, bytes = size, input_ms = input, backend_ms = work, images = visible }
    backend = backend + work
    if visible > 0 then images = images + 1 end
    times[i] = ms
    bytes = bytes + size
    if size > 0 then changed = changed + 1 end
    if ms > opts.budget then slow = slow + 1 end
  end
  table.sort(times)
  local function percentile(p) return times[math.ceil(#times * p / 100)] end
  return {
    action = name, native = opts.native, count = #times, budget_ms = opts.budget,
    initial_bytes = initial, bytes = bytes, changed_frames = changed, slow_frames = slow,
    p50_ms = percentile(50), p95_ms = percentile(95), p99_ms = percentile(99), max_ms = times[#times],
    samples = samples, backend_ms = backend, image_frames = images,
  }
end

return M
