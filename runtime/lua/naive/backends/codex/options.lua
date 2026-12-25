-- Session options offered by Codex, and how they map to its protocol.
local worker = naive --[[@as Naive.Worker]]
local M = {}

---@class Naive.CodexPermission
---@field label string
---@field detail string
---@field sandbox string For thread/start and thread/resume.
---@field policy string The same sandbox for turn/start.
---@field approval string

---@type table<string, Naive.CodexPermission>
local permissions = {
  ["read-only"] = {
    label = "Read only", detail = "Asks before changing anything",
    sandbox = "read-only", policy = "readOnly", approval = "on-request",
  },
  workspace = {
    label = "Edit project", detail = "Asks for network and other folders",
    sandbox = "workspace-write", policy = "workspaceWrite", approval = "on-request",
  },
  full = {
    label = "Full access", detail = "No sandbox and no questions",
    sandbox = "danger-full-access", policy = "dangerFullAccess", approval = "never",
  },
}
M.default_permission = "workspace"

---@return Naive.OptionSpec
local function permission_spec()
  local choices = {}
  for _, id in ipairs({ "read-only", "workspace", "full" }) do
    choices[#choices + 1] = { id = id, label = permissions[id].label, detail = permissions[id].detail }
  end
  return { id = "permissions", name = "Permissions", default = M.default_permission, choices = choices }
end

---@param value unknown
---@return string?
local function str(value)
  return type(value) == "string" and value ~= "" and value or nil
end

---@param model table
---@param configured? string
---@return Naive.OptionSpec[]?
local function reasoning(model, configured)
  local choices, default = {}, str(model.defaultReasoningEffort)
  for _, level in ipairs(type(model.supportedReasoningEfforts) == "table" and model.supportedReasoningEfforts or {}) do
    local id = str(level.reasoningEffort)
    if id then
      choices[#choices + 1] = { id = id, detail = str(level.description) }
      if id == configured then default = id end
    end
  end
  if #choices == 0 then return nil end
  return { { id = "reasoning", name = "Reasoning", default = default, choices = choices } }
end

---Read the user's Codex settings, then the model catalog. Neither uses tokens.
---@param rpc Naive.Rpc
---@param state Naive.CodexConfig
---@param publish fun(options: Naive.OptionSpec[])
function M.describe(rpc, state, publish)
  rpc:request("config/read", { includeLayers = false }, function(result)
    local config = type(result) == "table" and type(result.config) == "table" and result.config or {}
    state.developer = str(config.developer_instructions)
    state.questions = type(config.features) ~= "table" or config.features.default_mode_request_user_input ~= false
    state.summary = str(config.model_reasoning_summary)
    state.workspace = type(config.sandbox_workspace_write) == "table" and config.sandbox_workspace_write or nil
    local wanted, effort = str(config.model), str(config.model_reasoning_effort)
    ---@type Naive.OptionChoice[], string?, table<string, boolean>
    local models, default, seen = {}, nil, {}
    local function finish()
      if wanted and not seen[wanted] then
        -- A custom provider can serve models that the catalog does not list.
        table.insert(models, 1, {
          id = wanted, detail = "From your Codex config",
          options = effort and reasoning({ supportedReasoningEfforts = { { reasoningEffort = effort } } }, effort),
        })
      end
      -- Permissions do not depend on the catalog, so an error there keeps them usable.
      if #models == 0 then return publish({ permission_spec() }) end
      publish({
        { id = "model", name = "Model", default = wanted or default, choices = models },
        permission_spec(),
      })
    end
    ---@param cursor? string
    local function page(cursor)
      rpc:request("model/list", { cursor = cursor or worker.json.null }, function(list)
        local data = type(list) == "table" and list.data
        for _, model in ipairs(type(data) == "table" and data or {}) do
          local id = str(model.model)
          if id and not seen[id] then
            seen[id] = true
            if model.isDefault == true then default = id end
            models[#models + 1] = {
              id = id, label = str(model.displayName), detail = str(model.description),
              options = reasoning(model, effort),
            }
          end
        end
        local following = type(list) == "table" and str(list.nextCursor)
        if following and following ~= cursor then page(following) else finish() end
      end)
    end
    page()
  end)
end

---@param options table<string, string>
---@return Naive.CodexPermission?
local function permission(options)
  return permissions[options.permissions or M.default_permission]
end

---Whether every option can be applied. Never start with other permissions than requested.
---@param options table<string, string>
---@return string? problem
function M.problem(options)
  if not permission(options) then
    return "Unknown Codex permissions · " .. tostring(options.permissions)
  end
end

---@param options table<string, string>
---@return table
function M.thread(options)
  local level = assert(permission(options))
  return {
    model = options.model, sandbox = level.sandbox,
    approvalPolicy = level.approval, approvalsReviewer = "user",
  }
end

---Options can change between turns of one thread, so each turn repeats them.
---@param options table<string, string>
---@param state Naive.CodexConfig
---@return table
function M.turn(options, state)
  local level = assert(permission(options))
  local policy = { type = level.policy }
  local extra = state.workspace
  if level.policy == "workspaceWrite" and extra then
    -- An explicit policy replaces the one from config.toml. Keep its details.
    policy.networkAccess = extra.network_access == true
    policy.excludeSlashTmp = extra.exclude_slash_tmp == true
    policy.excludeTmpdirEnvVar = extra.exclude_tmpdir_env_var == true
    if worker.json.is_array(extra.writable_roots) then policy.writableRoots = extra.writable_roots end
  end
  return {
    model = options.model, effort = options.reasoning, summary = state.summary or "auto",
    sandboxPolicy = policy,
    approvalPolicy = level.approval, approvalsReviewer = "user",
  }
end

return M
