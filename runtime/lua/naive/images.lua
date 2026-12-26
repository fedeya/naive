local ui = require("naive.ui")
local M = {}

-- The worker measured restored files without decoding them. Only request
-- pixels for the part of the transcript being laid out, after this frame.
local previews, recent, running = {}, {}, 0
local generation = 0

-- Retain the images still being laid out even in a very large turn.
-- Otherwise each redraw could evict and request the same files forever.
local function remember(key)
  recent[#recent + 1] = key
  if #recent > 128 then
    local keep = {}
    for _, id in ipairs(recent) do
      if generation - previews[id].used <= 2 then
        keep[#keep + 1] = id
      else
        previews[id] = nil
      end
    end
    recent = keep
  end
  generation = generation + 1
end

local function cached(thumbnail)
  if not thumbnail.source then return thumbnail end
  local entry = previews[thumbnail.source.key]
  if entry and entry.done then return entry.image end
  return thumbnail
end

-- A viewer can keep a decoded table after the transcript has discarded
-- the placeholder. Remember the measured source without pinning the image.
local files = setmetatable({}, { __mode = "k" })

-- A turn can exceed the entire PNG budget. Repair each miss once across
-- the redraws caused by this batch, then allow future evictions to recover.
local repairs, attempts = {}, 0
local latest_idle

local function finished()
  running = running - 1
  if attempts > 0 and running == 0 then
    -- Only the last completion can start a full idle interval.
    local function idle()
      if latest_idle ~= idle or running > 0 then return end
      repairs, attempts, latest_idle = {}, 0, nil
    end
    latest_idle = idle
    naive.defer(100, idle)
  end
  naive.transcript.invalidate()
  ui.redraw()
end

local function recover(image, source)
  if type(image.graphic) ~= "string" then return image end
  local present, retained = naive.image.cached(image.graphic)
  if present then return image end
  local file = source and source.path and not source.video and source
  if not retained and not file then return image end

  local key = file and file.key or image.graphic
  local entry = file and previews[key]
  if entry and entry.failed and not retained then return image end
  -- Bound bookkeeping even if new images keep arriving without a pause.
  if repairs[key] == nil and attempts >= 128 then return image end
  if repairs[key] == nil and running < 2 then
    attempts = attempts + 1
    running = running + 1
    repairs[key] = true
    naive.defer(0, function()
      local decoded = retained and naive.image.decode(image)
      if not decoded and file then decoded = naive.image.decode(file) end
      if entry and not decoded then entry.failed = true end
      repairs[key] = false
      finished()
    end)
  end
  -- Keep the samples and click target. The viewer waits on a source
  -- until the original can be requested from the refreshed cache.
  if file and repairs[key] ~= false then
    return setmetatable({ source = file }, { __index = image })
  end
  return image
end

function M.resolve(thumbnail)
  local source = thumbnail.source
  if not source then return recover(thumbnail, files[thumbnail]) end
  local key = source.key
  if not previews[key] and running < 2 then
    running = running + 1
    local entry = { used = generation }
    previews[key] = entry
    naive.defer(0, function()
      if source.video then
        local bytes = require("naive.video").frame(source.path, key)
        if bytes then entry.image = naive.image.decode(bytes) end
      else
        local image = naive.image.decode(source)
        if image and image.width == thumbnail.width and image.height == thumbnail.height then
          entry.image = image
          files[image] = source
        end
      end
      entry.done = true
      remember(key)
      finished()
    end)
  end
  if previews[key] then previews[key].used = generation end
  local image = cached(thumbnail)
  if image and image ~= thumbnail then return recover(image, source) end
  return image
end

function M.action(thumbnail)
  return thumbnail.graphic and ("image:" .. thumbnail.graphic) or nil
end

-- Keep one copy of images that appear in both a tool and the reply.
local function collect(turns)
  local images, positions = {}, {}
  local function add(thumbnail)
    if type(thumbnail) ~= "table" then return end
    thumbnail = cached(thumbnail)
    if not thumbnail then return end
    local key = thumbnail.graphic or (thumbnail.source and thumbnail.source.key)
    if not key or positions[key] then return end
    images[#images + 1] = thumbnail
    positions[key] = #images
  end
  for _, turn in ipairs(turns) do
    for _, item in ipairs(turn.items) do
      local data = type(item.data) == "table" and item.data or {}
      add(data.thumbnail)
      if item.kind == "message" and type(data.images) == "table" then
        for _, image in ipairs(data.images) do
          if not image.video then add(image.thumbnail) end
        end
      end
    end
  end
  return images, positions
end

function M.open(key)
  local session = naive.windows.session()
  if session == 0 then return naive.notify("Open a session first") end
  local turns = naive.sessions.turns(session)
  if not turns then return naive.notify("History unavailable") end
  local images, positions = collect(turns)
  if #images == 0 then return naive.notify("No images in this session") end
  if key and not positions[key] then return naive.notify("Image unavailable") end
  return M.show(images, key and positions[key] or #images)
end

-- Terminal pixels per image pixel for the keys that zoom in steps.
M.presets = { 0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8 }
M.wheel = 1.1

function M.show(images, index)
  local spec
  -- Without a zoom, the image fits the view. x and y are the visible center.
  local zoom, x, y = nil, 0.5, 0.5
  -- Size of the view and of its cells in the last frame.
  local columns, rows, cell = 1, 1, nil
  local original, original_index, loading

  -- Match the range ui.image can draw so its crop and our pointer math agree.
  local function supported(scale)
    return math.max(0.001, math.min(1000, scale))
  end

  local function fit()
    local image = images[index]
    return supported(math.min(columns * cell.width / image.width, rows * cell.height / image.height))
  end

  -- Stop at the edges of the image. A side that fits stays centered.
  local function clamp(at, size, room)
    local half = room / (2 * zoom * size)
    return half >= 0.5 and 0.5 or math.min(1 - half, math.max(half, at))
  end

  local function move(to_x, to_y)
    local image = images[index]
    x = clamp(to_x, image.width, columns * cell.width)
    y = clamp(to_y, image.height, rows * cell.height)
  end

  -- Keep the image point at this distance from the center in place.
  local function set_zoom(value, from_x, from_y)
    if not cell then return end
    local image, old = images[index], zoom or fit()
    -- Stop when even the longer side is down to a single pixel.
    zoom = supported(math.max(value, 1 / math.max(image.width, image.height)))
    local shift = 1 / old - 1 / zoom
    move(x + (from_x or 0) * shift / image.width, y + (from_y or 0) * shift / image.height)
  end

  -- Opposite wheel steps can leave a rounding error at fit or a preset.
  local function same_scale(a, b)
    return math.abs(a - b) <= b * 1e-12
  end

  local function step(direction)
    return function()
      if not cell then return end
      local now = zoom or fit()
      local first, last = 1, #M.presets
      if direction < 0 then first, last = last, first end
      -- Fit can be far outside the presets. Approach the nearest one
      -- gradually instead of jumping from a large icon straight to 800%.
      local next_scale = now * M.wheel ^ direction
      for i = first, last, direction do
        local preset = M.presets[i]
        if (preset - now) * direction > 0 and not same_scale(now, preset) then
          if i == first and (preset - next_scale) * direction > 0 then break end
          return set_zoom(preset)
        end
      end
      set_zoom(next_scale)
    end
  end

  local function pan(by_columns, by_rows)
    if not zoom then return end
    local image = images[index]
    move(x + by_columns * cell.width / (zoom * image.width), y + by_rows * cell.height / (zoom * image.height))
  end

  local function overflows()
    return zoom and zoom > fit() and not same_scale(zoom, fit())
  end

  local function release()
    if original then original.graphic:release() end
    original, original_index = nil, nil
  end

  -- Show the preview while the original loads. Only one loads at a time.
  local function load()
    -- The first frame tells whether this terminal can show more than the preview.
    naive.sleep(10)
    while ui.is_open(spec) and original_index ~= index do
      release()
      local wanted = index
      local preview = M.resolve(images[wanted])
      if not preview then
        naive.notify("Image unavailable")
        break
      elseif preview.source then
        naive.sleep(10)
      else
        images[wanted] = preview
        if not cell then break end
        local image = naive.image.original(preview)
        if ui.is_open(spec) then
          original, original_index = image, wanted
          ui.redraw()
        elseif image then
          image.graphic:release()
        end
      end
    end
    loading = nil
  end

  local function start()
    -- A running loader follows index changes. Keep its handle until it exits.
    if not loading then loading = naive.task.spawn(load) end
  end

  local function browse(by)
    local target = math.max(1, math.min(#images, index + by))
    if target == index then return end
    index, zoom, x, y = target, nil, 0.5, 0.5
    start()
  end

  local function stop()
    if loading then
      loading:cancel()
      loading = nil
    end
    release()
  end

  local function close()
    stop()
    ui.close()
  end

  local function sideways(direction)
    return function()
      if overflows() then pan(direction * columns / 8, 0) else browse(direction) end
    end
  end
  local function vertical(direction)
    return function() pan(0, direction * rows / 8) end
  end

  local left, right, up, down = sideways(-1), sideways(1), vertical(-1), vertical(1)
  spec = {
    mode = "normal", on_close = stop,
    keys = { n = {
      q = close, ["<Esc>"] = close,
      h = left, ["<Left>"] = left, l = right, ["<Right>"] = right,
      k = up, ["<Up>"] = up, j = down, ["<Down>"] = down,
      ["0"] = function() zoom = nil end,
      ["1"] = function() set_zoom(1) end,
      ["2"] = function() set_zoom(2) end,
      ["+"] = step(1), ["="] = step(1), ["-"] = step(-1),
    } },
    render = function(ctx)
      local image = images[index]
      columns, rows, cell = math.max(1, ctx.width - 2), math.max(1, ctx.height - 2), ctx.cell
      if not cell then zoom = nil end
      if zoom then move(x, y) else x, y = 0.5, 0.5 end
      local scale = cell and (zoom or fit())
      local size = ("%d×%d"):format(image.width, image.height)
      if scale then
        local percent = scale < 0.01 and ("%.1f"):format(scale * 100) or math.floor(scale * 100 + 0.5)
        size = ("%s · %s%%"):format(size, percent)
      end
      local hints = {}
      if cell then hints[#hints + 1] = "scroll + - zoom   0 fit   1 100%   2 200%" end
      if overflows() then
        hints[#hints + 1] = "drag hjkl move"
      elseif #images > 1 then
        hints[#hints + 1] = "← → browse"
      end
      hints[#hints + 1] = "Esc close"
      local function footer() return " " .. table.concat(hints, "   ") .. " " end
      -- In a narrow window, keep the way out.
      while #hints > 1 and utf8.len(footer()) > ctx.width - 2 do table.remove(hints, 1) end
      return {
        width = ctx.width, height = ctx.height,
        view = ui.frame {
          ui.image {
            thumbnail = original_index == index and original or image,
            zoom = scale, x = x, y = y,
            on_scroll = function(steps, at)
              if not cell then return end
              local now = zoom or fit()
              local value = now * M.wheel ^ -steps
              -- Stop at the actual size on the way, where pixels stay sharp.
              if same_scale(value, 1) or (now - 1) * (value - 1) < 0 then value = 1 end
              set_zoom(value,
                (at.x - at.width / 2) * cell.width, (at.y - at.height / 2) * cell.height)
            end,
            on_drag = function(by_columns, by_rows) pan(-by_columns, -by_rows) end,
          },
          title = #images > 1 and (" Image %d/%d "):format(index, #images) or " Image ",
          status = " " .. size .. " ",
          footer = footer(),
          style = "accent",
        },
      }
    end,
  }
  ui.float(spec)
  -- Callers continue with their own action while it loads.
  start()
end

return M
