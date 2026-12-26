local containers = { mp4 = "mov", m4v = "mov", mov = "mov", mkv = "matroska", webm = "matroska" }

-- Composite a play button on the first frame, including for text terminals.
local poster = table.concat({
  "[0:V:0]scale=640:360:force_original_aspect_ratio=decrease[frame]",
  "color=black:s=64x64,format=yuva420p,"
    .. "geq=lum='if(lte(abs(Y-32)*1.5+X,49)*gte(X,24),235,16)':cb=128:cr=128:"
    .. "a='if(lte(hypot(X-32,Y-32),31),210,0)'[play]",
  "[frame][play]overlay=(W-w)/2:(H-h)/2:shortest=1",
}, ";")

local M = {}

function M.supports(ext)
  return containers[ext] ~= nil
end

function M.key(path, stat)
  if stat and stat.type == "file" and stat.mtime then
    return ("video:%d:%d:%s"):format(stat.mtime, stat.size, path)
  end
end

function M.frame(path, key)
  -- A restored message can outlive the file the worker measured.
  if key and key ~= M.key(path, naive.fs.stat(path)) then return end
  local container = containers[path:lower():match("%.([a-z0-9]+)$")]
  if not container then return end
  -- Only read the open file descriptor, even for media with external references.
  local result = naive.system({
    "ffmpeg", "-nostdin", "-v", "error", "-threads", "2",
    "-protocol_whitelist", "fd", "-f", container, "-i", "fd:",
    "-filter_complex", poster, "-frames:v", "1", "-c:v", "png", "-f", "image2pipe", "pipe:1",
  }, { cwd = "/", stdin_path = path, timeout = 1000, binary = true })
  if result.code == 0 then return result.stdout end
end

return M
