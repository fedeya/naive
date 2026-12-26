-- Only completed assistant messages can introduce local illustrations.
local worker = naive --[[@as Naive.Worker]]
local target = require("naive.link_target")
local extensions = { png = true, jpg = true, jpeg = true, gif = true, webp = true }

local containers = { mp4 = "mov", m4v = "mov", mov = "mov", mkv = "matroska", webm = "matroska" }

-- Composite a play button on the first frame, including for text terminals.
local poster = table.concat({
  "[0:V:0]scale=640:360:force_original_aspect_ratio=decrease[frame]",
  "color=black:s=64x64,format=yuva420p,"
    .. "geq=lum='if(lte(abs(Y-32)*1.5+X,49)*gte(X,24),235,16)':cb=128:cr=128:"
    .. "a='if(lte(hypot(X-32,Y-32),31),210,0)'[play]",
  "[frame][play]overlay=(W-w)/2:(H-h)/2:shortest=1",
}, ";")

-- Keep a few encoded frames for history reloads. Passing the bytes through
-- thumbnail again also restores the graphic if the shared cache evicted it.
local frames = {}
local function video(path, container)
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

  -- Only read the open file descriptor, even for media with external references.
  local result = worker.system({
    "ffmpeg", "-nostdin", "-v", "error", "-threads", "2",
    "-protocol_whitelist", "fd", "-f", container, "-i", "fd:",
    "-filter_complex", poster, "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "pipe:1",
  }, { stdin_path = path, timeout = 1000 })
  if result.code ~= 0 then return end
  local thumbnail = worker.thumbnail { bytes = result.stdout }
  if thumbnail and stat.mtime and #result.stdout <= 1024 * 1024 then
    table.insert(frames, 1, { path = path, size = stat.size, mtime = stat.mtime, bytes = result.stdout })
    if #frames > 8 then table.remove(frames) end
  end
  return thumbnail
end

local M = {}

function M.file(path, restored)
  return worker.thumbnail { path = path, placeholder = restored and { 128, 128, 128, 48 } or nil }
end

function M.message(text, cwd, restored)
  if not text:find("[", 1, true) then return end
  local images, seen, attempts = {}, {}, 0
  for _, link in ipairs(worker.markdown_links(text)) do
    local path = target(link.url, true)
    if path and path:sub(1, 2) == "./" then
      path = cwd and (cwd .. "/" .. path:sub(3))
    end
    local ext = path and path:lower():match("%.([a-z0-9]+)$")
    local container = containers[ext]
    if (extensions[ext] or container) and not seen[path] and not path:lower():match("^https?://") then
      seen[path] = true
      attempts = attempts + 1
      local thumbnail
      if container then
        thumbnail = video(path, container)
      else
        thumbnail = M.file(path, restored)
      end
      if thumbnail then
        images[#images + 1] = { offset = link.offset, thumbnail = thumbnail, video = container and path }
      end
      if attempts == 8 or #images == 4 then break end
    end
  end
  if #images > 0 then return { images = images } end
end

return M
