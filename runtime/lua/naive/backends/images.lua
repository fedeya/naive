local worker = naive --[[@as Naive.Worker]]
local target = require("naive.link_target")
local extensions = { png = true, jpg = true, jpeg = true, gif = true, webp = true }

local video = require("naive.video")

-- Keep a few encoded frames for history reloads. Passing the bytes through
-- thumbnail again also restores the graphic if the shared cache evicted it.
local frames = {}
local function poster(path, restored)
  if not worker.system then return end
  local stat = worker.fs.stat(path)
  if not stat or stat.type ~= "file" then return end
  for i, frame in ipairs(frames) do
    if frame.path == path then
      table.remove(frames, i)
      if frame.size == stat.size and frame.mtime == stat.mtime then
        table.insert(frames, 1, frame)
        return worker.thumbnail { bytes = frame.bytes }
      end
      break
    end
  end

  if restored and stat.mtime then
    -- Each base64 group holds three muted gray pixels (128, 128, 128, 48).
    -- Reserve a widescreen frame while the UI waits for the actual aspect ratio.
    return {
      width = 640, height = 360, columns = 16, rows = 9, rgba = ("gICAMICAgDCAgIAw"):rep(48),
      source = { path = path, key = video.key(path, stat), video = true },
    }
  end
  local bytes = video.frame(path)
  if not bytes then return end
  local thumbnail = worker.thumbnail { bytes = bytes }
  if thumbnail and stat.mtime and #bytes <= 1024 * 1024 then
    table.insert(frames, 1, { path = path, size = stat.size, mtime = stat.mtime, bytes = bytes })
    if #frames > 8 then table.remove(frames) end
  end
  return thumbnail
end

local M = {}

-- One collector per result, including replacements of an ACP tool's content.
-- Keep the first preview inline and retain block positions even for repeats.
function M.tool()
  local attempts, count = 0, 0
  return function(data, index, encoded)
    if type(encoded) ~= "string" or attempts == 8 or count == 4 then return end
    attempts = attempts + 1
    local thumbnail = worker.thumbnail { base64 = encoded }
    if not thumbnail then return end
    count = count + 1
    if count == 1 then
      data.thumbnail, data.thumbnail_index, data.images = thumbnail, index, nil
    else
      data.images = data.images or {}
      data.images[#data.images + 1] = { index = index, thumbnail = thumbnail }
    end
  end
end

function M.file(path, restored)
  return worker.thumbnail { path = path, placeholder = restored and { 128, 128, 128, 48 } or nil }
end

local function has_media_ext(text)
  local lower = text:lower()
  for ext in pairs(extensions) do
    if lower:find("." .. ext, 1, true) then return true end
  end
  for _, ext in ipairs({ ".mp4", ".m4v", ".mov", ".mkv", ".webm" }) do
    if lower:find(ext, 1, true) then return true end
  end
  return false
end

function M.message(text, cwd, restored)
  if not text:find("[", 1, true) or not has_media_ext(text) then return end
  local images, seen, attempts = {}, {}, 0
  for _, link in ipairs(worker.markdown_links(text)) do
    local path = target(link.url, true)
    if path and path:sub(1, 2) == "./" then
      path = cwd and (cwd .. "/" .. path:sub(3))
    end
    local ext = path and path:lower():match("%.([a-z0-9]+)$")
    local is_video = video.supports(ext)
    if (extensions[ext] or is_video) and not seen[path] and not path:lower():match("^https?://") then
      seen[path] = true
      attempts = attempts + 1
      local thumbnail
      if is_video then
        thumbnail = poster(path, restored)
      else
        thumbnail = M.file(path, restored)
      end
      if thumbnail then
        images[#images + 1] = { offset = link.offset, thumbnail = thumbnail, video = is_video and path }
      end
      if attempts == 8 or #images == 4 then break end
    end
  end
  if #images > 0 then return { images = images } end
end

return M
