local ui = require("naive.ui")
local link_target = require("naive.link_target")
local video = require("naive.video")
local M = {}

local previews, recent, running = {}, {}, 0
local generation = 0
local animations, anim_order, anim_running = {}, {}, 0
local current_pass, previous_pass, last_probe_ms
local MAX_ANIMATIONS = 8

M.animate_inline = true

local function now_ms()
  return naive.now_ms and naive.now_ms() or 0
end

local function animation_active(entry)
  return not entry.done
    or (current_pass ~= nil and entry.seen_pass == current_pass)
    or (previous_pass ~= nil and entry.seen_pass == previous_pass)
end

local function find_evictable_animation()
  for i = 1, #anim_order do
    local key = anim_order[i]
    local entry = animations[key]
    if not entry or not animation_active(entry) then
      return i, key, entry
    end
  end
end

local function evict_animation()
  local i, key, entry = find_evictable_animation()
  if not i then return false end
  table.remove(anim_order, i)
  animations[key] = nil
  if entry and entry.anim and entry.anim.release then
    entry.anim:release()
  end
  return true
end

local function touch_animation(key)
  for i = #anim_order, 1, -1 do
    if anim_order[i] == key then
      table.remove(anim_order, i)
      break
    end
  end
  anim_order[#anim_order + 1] = key
  while #anim_order > MAX_ANIMATIONS do
    if not evict_animation() then break end
  end
end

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

local sources = setmetatable({}, { __mode = "v" })
local persisted, persisted_order = {}, {}
local visible, attempted, loading = {}, {}, {}

local function remember_source(key, source)
  if not key or not source then return end
  if persisted[key] == nil then
    if #persisted_order >= 256 then
      persisted[table.remove(persisted_order, 1)] = nil
    end
    persisted_order[#persisted_order + 1] = key
  end
  persisted[key] = source
end

local function source_for(key)
  return key and (sources[key] or persisted[key]) or nil
end

local function decode_source(source)
  if source.video then
    local bytes = video.frame(source.path, source.key)
    return bytes and naive.image.decode(bytes) or nil
  end
  return naive.image.decode(source)
end

function M.media_source(path, cwd)
  if type(path) ~= "string" or path == "" then return nil end
  if path:sub(1, 2) == "./" then
    path = cwd and (cwd .. "/" .. path:sub(3)) or nil
  elseif path:sub(1, 1) ~= "/" then
    path = cwd and (cwd .. "/" .. path) or nil
  end
  if not path or path:lower():match("^https?://") then return nil end
  local ext = path:lower():match("%.([a-z0-9]+)$")
  return video.supports(ext) and { path = path, video = true } or { path = path }
end

function M.markdown_links(text)
  local map = {}
  if type(text) ~= "string" or text == "" or not (naive.markdown and naive.markdown.links) then return map end
  for _, link in ipairs(naive.markdown.links(text)) do
    map[link.offset] = link.url
  end
  return map
end

function M.entry_source(entry, cwd, links_fn)
  if type(entry) ~= "table" then return nil end
  if type(entry.video) == "string" then return { path = entry.video, video = true } end
  if type(entry.path) == "string" then return M.media_source(entry.path, cwd) end
  local url = type(entry.url) == "string" and entry.url or nil
  if not url and math.type(entry.offset) == "integer" and entry.offset > 0 and links_fn then
    url = links_fn()[entry.offset]
  end
  local path = url and link_target(url, true)
  if path and not path:lower():match("^https?://") then return M.media_source(path, cwd) end
end

function M.tool_source(item, cwd)
  local data = type(item) == "table" and type(item.data) == "table" and item.data or nil
  if not data then return nil end
  local path = type(data.path) == "string" and data.path
    or type(data.input) == "table" and type(data.input.file_path) == "string" and data.input.file_path
  return path and M.media_source(path, cwd) or nil
end

local repair = ui.loader(function(key)
  if not visible[key] or attempted[key] or loading[key] or running >= 2 then return end
  local present, retained = naive.image.cached(key)
  local source = source_for(key)
  if present or not (retained or source) then return end
  running = running + 1
  attempted[key], loading[key] = true, true
  local _guard <close> = setmetatable({}, {
    __close = function()
      loading[key] = nil
      running = running - 1
    end,
  })
  local ok, image
  if retained then ok, image = pcall(naive.image.decode, { graphic = key }) end
  if not (ok and image) and source then pcall(decode_source, source) end
  ui.redraw()
end, 2)

function naive.image.on_missing(rows)
  visible = rows
  for key in pairs(attempted) do
    if rows[key] == nil then attempted[key] = nil end
  end
  for key, missing in pairs(rows) do
    if missing and not attempted[key] and not loading[key] and running < 2 then
      local present, retained = naive.image.cached(key)
      if not present and (retained or source_for(key)) then repair(key) end
    end
  end
end

local request = ui.loader(function(key, thumbnail)
  if previews[key] or running >= 2 then return end
  local source = thumbnail.source
  running = running + 1
  local entry = { used = generation }
  previews[key] = entry
  local _guard <close> = setmetatable({}, {
    __close = function()
      entry.done = true
      remember(key)
      running = running - 1
    end,
  })
  if source.video then
    local ok, bytes = pcall(video.frame, source.path, key)
    if ok and bytes then
      local dec_ok, image = pcall(naive.image.decode, bytes)
      if dec_ok and image then
        entry.image = image
        if image.graphic then
          entry.source = source
          sources[image.graphic] = source
        end
      end
    end
  else
    local ok, image = pcall(naive.image.decode, source)
    if ok and image and image.width == thumbnail.width and image.height == thumbnail.height then
      entry.image = image
      if image.graphic then
        entry.source = source
        sources[image.graphic] = source
      end
    end
  end
  naive.transcript.invalidate()
  ui.redraw()
end, 2)

function M.resolve(thumbnail, fallback)
  if not thumbnail.source then
    if thumbnail.graphic and fallback and not sources[thumbnail.graphic] then
      remember_source(thumbnail.graphic, fallback)
    end
    return thumbnail
  end
  local key = thumbnail.source.key
  if previews[key] then
    previews[key].used = generation
  elseif running < 2 then
    request(key, thumbnail)
  end
  return cached(thumbnail)
end

local load_animation = ui.loader(function(key, thumbnail)
  if animations[key] or anim_running >= 2 or not (naive.image and naive.image.frames) then return end
  if #anim_order >= MAX_ANIMATIONS and not evict_animation() then return end
  anim_running = anim_running + 1
  local entry = { seen_pass = current_pass }
  animations[key] = entry
  touch_animation(key)
  local _guard <close> = setmetatable({}, {
    __close = function()
      entry.done = true
      anim_running = anim_running - 1
      ui.redraw()
    end,
  })
  local ok, anim = pcall(naive.image.frames, thumbnail)
  if not (ok and anim) then
    local source = source_for(key)
    if source and not source.video then
      ok, anim = pcall(naive.image.frames, source)
    end
  end
  if ok and type(anim) == "table" and type(anim.frames) == "table" and #anim.frames > 1 then
    if animations[key] == entry then
      entry.anim = anim
    elseif anim.release then
      anim:release()
    end
  end
end, 2)

function M.is_animated(thumbnail)
  return type(thumbnail) == "table" and thumbnail.animated == true and type(thumbnail.graphic) == "string"
end

function M.frame_at(anim, elapsed_ms)
  local frames = type(anim) == "table" and anim.frames
  if type(frames) ~= "table" or #frames == 0 then return nil, nil end
  if #frames == 1 then return 1, nil end
  local total = anim.total_ms
  if not total then
    total = 0
    for _, frame in ipairs(frames) do
      total = total + math.max(1, frame.delay_ms or 100)
    end
    anim.total_ms = total
  end
  elapsed_ms = math.max(0, math.floor(elapsed_ms or 0))
  local loops = anim.loops or 0
  if loops > 0 and elapsed_ms >= loops * total then
    return #frames, nil
  end
  local t = elapsed_ms % total
  local acc = 0
  for i, frame in ipairs(frames) do
    local delay = math.max(1, frame.delay_ms or 100)
    acc = acc + delay
    if t < acc then
      return i, acc - t
    end
  end
  return #frames, nil
end

function M.animate(thumbnail, now)
  if not M.animate_inline or not M.is_animated(thumbnail) then return thumbnail, nil end
  now = now or now_ms()
  if now ~= current_pass then
    previous_pass = current_pass
    current_pass = now
  end
  local key = thumbnail.graphic
  local entry = animations[key]
  if entry then
    entry.seen_pass = current_pass
    touch_animation(key)
    if entry.anim then
      entry.started_ms = entry.started_ms or now
      local idx, delay = M.frame_at(entry.anim, now - entry.started_ms)
      return entry.anim.frames[idx] or thumbnail, delay
    end
    return thumbnail, nil
  end
  if #anim_order >= MAX_ANIMATIONS and not find_evictable_animation() then
    local maybe_offscreen = false
    for i = 1, #anim_order do
      local cached_entry = animations[anim_order[i]]
      if
        cached_entry
        and cached_entry.done
        and previous_pass ~= nil
        and cached_entry.seen_pass == previous_pass
        and cached_entry.seen_pass ~= current_pass
      then
        maybe_offscreen = true
        break
      end
    end
    if maybe_offscreen then
      local elapsed = last_probe_ms and (now - last_probe_ms) or nil
      if elapsed and elapsed > 0 and elapsed < 250 then
        return thumbnail, 250 - elapsed
      end
      last_probe_ms = now
      return thumbnail, 16
    end
    return thumbnail, nil
  end
  if anim_running < 2 then
    load_animation(key, thumbnail)
  end
  return thumbnail, nil
end

function M.action(thumbnail)
  return thumbnail.graphic and ("image:" .. thumbnail.graphic) or nil
end

local function collect(turns, cwd)
  local images, positions = {}, {}
  local last
  local function add(thumbnail, fallback)
    if type(thumbnail) ~= "table" then return end
    thumbnail = cached(thumbnail)
    if not thumbnail then return end
    local key = thumbnail.graphic or (thumbnail.source and thumbnail.source.key)
    if not key then return end
    if thumbnail.graphic and fallback and not sources[thumbnail.graphic] then
      remember_source(thumbnail.graphic, fallback)
    end
    if not positions[key] then
      images[#images + 1] = thumbnail
      positions[key] = #images
    end
    last = positions[key]
  end
  for _, turn in ipairs(turns) do
    for _, item in ipairs(turn.items) do
      local data = type(item.data) == "table" and item.data or {}
      add(data.thumbnail, M.tool_source(item, cwd))
      if (item.kind == "message" or data.thumbnail) and type(data.images) == "table" then
        local links
        local function get_links()
          if links == nil then
            local text = type(item.text) == "string" and item.text
              or type(item.chunks) == "table" and table.concat(item.chunks)
            links = M.markdown_links(text)
          end
          return links
        end
        for _, image in ipairs(data.images) do
          if type(image) == "table" and not image.video then
            add(image.thumbnail, M.entry_source(image, cwd, get_links))
          end
        end
      end
    end
  end
  return images, positions, last
end

function M.open(key)
  local session = naive.windows.session()
  if session == 0 then return naive.notify("Open a session first") end
  local turns = naive.sessions.turns(session)
  if not turns then return naive.notify("History unavailable") end
  local ok, list = pcall(function()
    return naive.sessions.list and naive.sessions.list({ id = session })
  end)
  local info = ok and type(list) == "table" and list[1] or nil
  local images, positions, last = collect(turns, info and info.cwd or nil)
  if key and not positions[key] then
    local rendered = require("naive.markdown").find_image(key)
    if rendered then
      images[#images + 1] = rendered
      positions[key] = #images
    end
  end
  if #images == 0 then return naive.notify("No images in this session") end
  if key and not positions[key] then return naive.notify("Image unavailable") end
  return M.show(images, key and positions[key] or last)
end

M.presets = { 0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8 }
M.wheel = 1.1

local function quality(image, shown)
  local w, h = naive.image.resolution(shown)
  if not w then return "Samples only" end
  if w >= image.width and h >= image.height then return end
  return ("Reduced to %d×%d"):format(w, h)
end

function M.show(images, index)
  local spec
  local zoom, x, y = nil, 0.5, 0.5
  local columns, rows, cell = 1, 1, nil
  local original, animation, loaded_index, loading
  local playing, frame_index, started_ms, paused_elapsed = true, 1, 0, 0

  local function supported(scale)
    return math.max(0.001, math.min(1000, scale))
  end

  local function fit()
    local image = images[index]
    return math.min(columns * cell.width / image.width, rows * cell.height / image.height)
  end

  local function clamp(at, size, room)
    local half = room / (2 * zoom * size)
    return half >= 0.5 and 0.5 or math.min(1 - half, math.max(half, at))
  end

  local function move(to_x, to_y)
    local image = images[index]
    x = clamp(to_x, image.width, columns * cell.width)
    y = clamp(to_y, image.height, rows * cell.height)
  end

  local function set_zoom(value, from_x, from_y)
    if not cell then return end
    local image, old = images[index], zoom or fit()
    local target = supported(math.max(value, 1 / math.max(image.width, image.height)))
    if value > old and target <= old then return end
    zoom = target
    local shift = 1 / old - 1 / zoom
    move(x + (from_x or 0) * shift / image.width, y + (from_y or 0) * shift / image.height)
  end

  local function same_scale(a, b)
    return math.abs(a - b) <= b * 1e-12
  end

  local function step(direction)
    return function()
      if not cell then return end
      local now = zoom or fit()
      local first, last = 1, #M.presets
      if direction < 0 then first, last = last, first end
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
    if not cell or not zoom then return end
    local image = images[index]
    move(x + by_columns * cell.width / (zoom * image.width), y + by_rows * cell.height / (zoom * image.height))
  end

  local function overflows()
    return cell and zoom and zoom > fit() and not same_scale(zoom, fit())
  end

  local function release()
    if original then original.graphic:release() end
    if animation and animation.release then animation:release() end
    original, animation, loaded_index = nil, nil, nil
    playing, frame_index, started_ms, paused_elapsed = true, 1, 0, 0
  end

  local function frame_offset(anim, target)
    local acc = 0
    for i = 1, math.max(0, target - 1) do
      acc = acc + math.max(1, anim.frames[i].delay_ms or 100)
    end
    return acc
  end

  local function toggle_play()
    local anim = loaded_index == index and animation
    if not anim then return end
    local now = now_ms()
    if playing then
      paused_elapsed = math.max(0, now - started_ms)
      playing = false
    else
      local total = anim.total_ms or 0
      if (anim.loops or 0) > 0 and total > 0 and paused_elapsed >= anim.loops * total then
        paused_elapsed, frame_index = 0, 1
      end
      started_ms = now - paused_elapsed
      playing = true
    end
  end

  local function step_frame(delta)
    local anim = loaded_index == index and animation
    if not anim then return end
    local count = #anim.frames
    if count < 2 then return end
    frame_index = ((frame_index - 1 + delta) % count) + 1
    paused_elapsed = frame_offset(anim, frame_index)
    playing = false
  end

  local function load()
    local _guard <close> = setmetatable({}, {
      __close = function() loading = nil end,
    })
    naive.sleep(10)
    while ui.is_open(spec) and loaded_index ~= index do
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
        local source = source_for(preview.graphic)
        local anim
        if M.is_animated(preview) and naive.image.frames then
          local ok, decoded = pcall(naive.image.frames, preview)
          if not (ok and decoded) and source and not source.video and index == wanted then
            ok, decoded = pcall(naive.image.frames, source)
          end
          if ok and type(decoded) == "table" and type(decoded.frames) == "table" and #decoded.frames > 1 then
            anim = decoded
          end
        end
        if anim then
          if ui.is_open(spec) and index == wanted then
            animation, loaded_index = anim, wanted
            playing, frame_index, started_ms, paused_elapsed = true, 1, now_ms(), 0
            ui.redraw()
          elseif anim.release then
            anim:release()
          end
        else
          if not cell then break end
          local image = naive.image.original(preview)
          if not image and source and index == wanted and not naive.image.cached(preview.graphic) then
            local ok, restored = pcall(decode_source, source)
            if ok and restored and restored.graphic == preview.graphic and index == wanted then
              image = naive.image.original(restored)
            end
          end
          if ui.is_open(spec) then
            original, loaded_index = image, wanted
            ui.redraw()
          elseif image then
            image.graphic:release()
          end
        end
      end
    end
  end

  local function start()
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
      ["<Space>"] = toggle_play,
      [","] = function() step_frame(-1) end,
      ["."] = function() step_frame(1) end,
      ["0"] = function()
        if cell then zoom, x, y = nil, 0.5, 0.5 end
      end,
      ["1"] = function() set_zoom(1) end,
      ["2"] = function() set_zoom(2) end,
      ["+"] = step(1), ["="] = step(1), ["-"] = step(-1),
    } },
    render = function(ctx)
      local image = images[index]
      columns, rows, cell = math.max(1, ctx.width - 2), math.max(1, ctx.height - 2), ctx.cell
      if cell and zoom then move(x, y) end
      local shown, delay = image, nil
      local anim = loaded_index == index and animation or nil
      if anim then
        if playing then
          local now = ctx.elapsed_ms or now_ms()
          local idx, next_delay = M.frame_at(anim, now - started_ms)
          frame_index = idx or 1
          if next_delay then
            delay = next_delay
          else
            playing = false
            paused_elapsed = (anim.loops or 1) * (anim.total_ms or 0)
          end
        end
        shown = anim.frames[frame_index] or image
      elseif loaded_index == index and original then
        shown = original
      end
      local scale = cell and (zoom or fit())
      local size = ("%d×%d"):format(image.width, image.height)
      if scale then
        local percent = scale < 0.01 and ("%.1f"):format(scale * 100) or math.floor(scale * 100 + 0.5)
        size = ("%s · %s%%"):format(size, percent)
      end
      if anim then
        size = ("%s · %d/%d"):format(size, frame_index, #anim.frames)
        if not playing then size = size .. " · paused" end
      end
      local detail = cell and loaded_index == index and quality(image, shown)
      local hints = {}
      if cell then hints[#hints + 1] = "scroll + - zoom   0 fit   1 100%   2 200%" end
      if anim then
        hints[#hints + 1] = (playing and "Space pause" or "Space play") .. "   , . frame"
      end
      if overflows() then
        hints[#hints + 1] = "drag hjkl move"
      elseif #images > 1 then
        hints[#hints + 1] = "← → browse"
      end
      hints[#hints + 1] = "Esc close"
      local function footer() return " " .. table.concat(hints, "   ") .. " " end
      if detail then table.insert(hints, 1, detail) end
      local first_key = detail and 2 or 1
      while #hints > first_key and utf8.len(footer()) > columns do table.remove(hints, first_key) end
      if detail and utf8.len(footer()) > columns then hints[2] = "Esc" end
      if detail and utf8.len(footer()) > columns then
        hints[1] = detail:match("^%S+")
        if utf8.len(footer()) > columns then hints[1] = "Low" end
      end
      return {
        width = ctx.width, height = ctx.height,
        view = ui.card {
          width = ctx.width, height = ctx.height,
          ui.image {
            thumbnail = shown,
            zoom = cell and zoom, x = cell and x, y = cell and y,
            on_scroll = function(steps, at)
              if not cell then return end
              local now = zoom or fit()
              local value = now * M.wheel ^ -steps
              if same_scale(value, 1) or (now - 1) * (value - 1) < 0 then value = 1 end
              set_zoom(value,
                (at.x - at.width / 2) * cell.width, (at.y - at.height / 2) * cell.height)
            end,
            on_drag = function(by_columns, by_rows) pan(-by_columns, -by_rows) end,
          },
          title = #images > 1 and ("Image %d/%d"):format(index, #images) or "Image",
          status = size,
          footer = { ui.span(footer(), "muted") },
        },
      }, delay
    end,
  }
  ui.float(spec)
  start()
end

return M
