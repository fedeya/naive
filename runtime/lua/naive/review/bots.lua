-- Compact only recognized report formats. Keep the source comment available
-- for deployment URLs, precise timestamps, setup instructions and new fields.
local width = naive.str.width

local function deployment(row)
  local function label(cell)
    return cell:match("%[([^%]]+)%]%(https?://")
  end
  local project = label(row[1])
  local status = label(row[2]:gsub("!%b[]%b()", ""))
  local actions = row[3]:gsub("%[([^%]]+)%]%b()", "%1")
  local date, time = row[4]:match('datetime="%d%d%d%d%-(%d%d%-%d%d)T(%d%d:%d%d)[%d:%.]*Z"')
  if not (project and status and time) then return end
  if status == "Ready" then status = "✓ Ready" end
  return { project, status, actions, date .. " " .. time .. "Z" }
end

local function review(row)
  local kind = row[1]:match("%*%*(.-)%*%*")
  local state = row[2]:match("%*%*(.-)%*%*")
  local commit = row[3]:match("^`(%x+)`$")
  if not (kind and state and commit) then return end
  if row[2]:find("✅", 1, true) then state = "✓ " .. state end
  return { kind == "Code Review" and "Code" or kind, state, commit, row[4] }
end

local function report(body, header, labels, parse, cells)
  local _, at = body:find(header .. "\n", 1, true)
  if not at then return end
  local data, lengths, links = {}, {}, {}
  for i, name in ipairs(labels) do lengths[i] = width(name) end
  while body:sub(at + 1, at + 1) == "|" do
    local line = body:match("^[^\n]+", at + 1)
    at = at + #line + 1
    if not line:match("^[| :%-]+$") then
      local fields = {}
      for field in line:gmatch("|([^|]*)") do fields[#fields + 1] = field:match("^%s*(.-)%s*$") end
      if fields[5] == "" then fields[5] = nil end
      if #fields ~= 4 then return end
      local row = parse(fields)
      if not row then return end
      for i, value in ipairs(row) do lengths[i] = math.max(lengths[i], width(value)) end
      data[#data + 1] = row
      -- HTML shows link labels. Also expose the deployment URLs on expansion.
      if parse == deployment then
        for _, field in ipairs(fields) do
          for label, url in field:gsub("!%b[]%b()", ""):gmatch("%[([^%]]+)%]%((https?://[^)]+)%)") do
            links[#links + 1] = "**" .. label .. "**  " .. url
          end
        end
      end
    end
  end
  if #data == 0 then return end
  local lines, columns, longest = {}, 3 * (#labels - 1), 0
  for i, name in ipairs(labels) do
    columns = columns + lengths[i]
    longest = math.max(longest, width(name))
  end
  if columns <= cells then
    lines = { "| " .. table.concat(labels, " | ") .. " |", "| --- | --- | --- | --- |" }
    for _, row in ipairs(data) do lines[#lines + 1] = "| " .. table.concat(row, " | ") .. " |" end
  else
    for _, row in ipairs(data) do
      for i, value in ipairs(row) do
        local pad = string.rep(" ", longest - width(labels[i]) + 2)
        lines[#lines + 1] = "**" .. labels[i] .. "**" .. pad .. value
      end
      lines[#lines + 1] = ""
    end
  end
  return table.concat(lines, "\n"), #links > 0 and table.concat(links, "\n") or nil
end

return function(login, body, cells)
  login = login:gsub("^app/", ""):gsub("%[bot%]$", "")
  if login ~= "vercel" and login ~= "chatgpt-codex-connector" then return end
  body = body:gsub("\r\n", "\n")
  if login == "vercel" then
    local header = "| Project | Deployment | Actions | Updated |"
    return report(body, header, { "Project", "Deployment", "Actions", "Updated" }, deployment, cells)
  else
    if body:find("<!-- codex-pull-request-review-summary -->", 1, true) then
      local header = "| Review | Status | Commit | Review trigger |"
      return report(body, header, { "Review", "Status", "Commit", "Trigger" }, review, cells)
    end
    local brief = body:gsub("<details>%s*<summary>[^\n]-About Codex in GitHub</summary>.-</details>%s*$", "")
    brief = brief:gsub("\nhttps://github%.com/[^/\n]+/[^/\n]+/blob/%x+/([^\n]+)#L(%d+)([%dL%-]*)\n",
      function(path, start, range) return "\n`" .. path .. ":" .. start .. range:gsub("L", "") .. "`\n" end)
    if brief ~= body then
      brief = brief:gsub("^%s*<!%-%- codex%-[^\n]-%-%->%s*", "")
      brief = brief:gsub("%*%*<sub><sub>!%[(P%d+) Badge%]%b()</sub></sub>", "**%1")
      return brief
    end
  end
end
