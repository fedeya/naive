-- Convert ISO 8601 to Unix seconds. Interpret the date in UTC before applying
-- the explicit zone offset, because os.time alone assumes local time.
---@param value unknown
---@return number?
return function(value)
  if type(value) ~= "string" then return end
  local y, m, d, h, min, sec, zone = value:match("^(%d+)%-(%d+)%-(%d+)T(%d+):(%d+):(%d+)[%.%d]*(.*)$")
  if not y then return end
  local sign, hours, minutes = zone:match("^([+-])(%d%d):?(%d%d)$")
  if zone ~= "Z" and not sign then return end
  local offset = sign and (hours * 60 + minutes) * 60 * (sign == "-" and -1 or 1) or 0
  local local_time = os.time { year = y, month = m, day = d, hour = h, min = min, sec = sec }
  local utc = os.date("!*t", local_time)
  utc.isdst = nil
  return local_time + os.difftime(local_time, os.time(utc)) - offset
end
