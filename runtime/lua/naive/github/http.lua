-- Let gh select the active github.com account. Share its token across reads
-- for a minute, but always check the account again before a write.
local cached
local function forget() cached = nil end

local function authenticate(read, done)
  if read and cached then return done(cached, true) end
  naive.system({ "gh", "auth", "token", "--hostname", "github.com" }, {
    cwd = "/", timeout = 10000, env = { GH_PROMPT_DISABLED = "1" },
  }, function(result)
    local token = not result.error and result.code == 0 and result.stdout:match("^(%S+)%s*$")
    if not token then
      cached = nil
      return done(nil)
    end
    cached = token
    naive.defer(60000, forget)
    done(token)
  end)
end

local function request(method, path, payload, done)
  local read = method == "GET" or (path == "graphql" and payload.query:match("^%s*query") ~= nil)
  local body = payload and naive.json.encode(payload)
  local function attempt(retry)
    authenticate(read, function(token, reused)
      if not token then return done(nil, "Sign in to GitHub with gh auth login") end
      naive.net.request("https://api.github.com/" .. path, {
        method = method, body = body, redirect = false,
        headers = { Authorization = "Bearer " .. token, ["Content-Type"] = "application/json" },
      }, function(response)
        if response.error then
          local reason = response.error:lower()
          if retry and (reason:find("timed out", 1, true) or reason:find("timeout", 1, true)) then
            return naive.defer(1000, function() attempt(false) end, true)
          end
          return done(nil, response.error)
        end
        if response.status == 401 then
          if cached == token then cached = nil end
          if retry and reused then return attempt(false) end
        end
        local data = naive.json.decode(response.body)
        if response.status < 200 or response.status >= 300 then
          local message = type(data) == "table" and data.message
          return done(nil, type(message) == "string" and message or "GitHub HTTP " .. response.status)
        end
        if type(data) ~= "table" then return done(nil, "Invalid GitHub response") end
        done(data, nil, response.headers)
      end)
    end)
  end
  attempt(read)
end

local function graphql(query, variables, done)
  request("POST", "graphql", { query = query, variables = variables }, function(result, err)
    if err then return done(nil, err) end
    if result.errors or type(result.data) ~= "table" then return done(nil, "GitHub query failed") end
    done(result.data)
  end)
end

return { request = request, graphql = graphql }
