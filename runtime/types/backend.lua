---@meta

---@alias Naive.Outcome "completed"|"interrupted"|"failed"
---@alias Naive.RpcId integer|string
---@alias Naive.RpcCallback fun(result: table?, err: Naive.RpcError?)
---@alias Naive.RpcHandler fun(params: table, id: Naive.RpcId?, method: string)
---@alias Naive.HistoryDone fun(turns: Naive.HistoricalTurn[]?, reason?: string, older?: string, join?: fun(run: Naive.Run), prompt?: string, native_turn_id?: string)

---@class Naive.Json
---@field null lightuserdata
---@field is_array fun(value: unknown): boolean
---@field encode fun(value: unknown): string
---@field decode fun(text: string): unknown, string? The value, or nil and an error.

---@class Naive.RpcError
---@field code integer
---@field message string
---@field data? unknown

---@class Naive.RpcMessage
---@field jsonrpc? string
---@field id? Naive.RpcId
---@field method? string
---@field params? table
---@field result? table
---@field error? Naive.RpcError

---@class Naive.Rpc
---@field jsonrpc? string Version field to include in outgoing messages.
---@field request fun(self: Naive.Rpc, method: string, params: table, callback: Naive.RpcCallback)
---@field notify fun(self: Naive.Rpc, method: string, params: table)
---@field reply fun(self: Naive.Rpc, id: Naive.RpcId, result: table)
---@field reject fun(self: Naive.Rpc, id: Naive.RpcId, code: integer, message: string)
---@field on fun(self: Naive.Rpc, method: string, callback: Naive.RpcHandler)

---@class Naive.OptionChoice
---@field id string
---@field label? string Defaults to the ID.
---@field detail? string
---@field options? Naive.OptionSpec[] Options that exist only with this choice.

---@class Naive.OptionSpec
---@field id string
---@field name string
---@field default? string Defaults to the first choice.
---@field strict? boolean Forward unsupported values to submit for validation instead of substituting a default.
---@field choices Naive.OptionChoice[]

---@class Naive.RequestAction
---@field id string
---@field label string
---@field detail? string

---@class Naive.RequestSpec
---@field data? table Optional JSON metadata for UI plugins. Set `item` to the ID of the transcript item it is about.
---@field id string Unique for this run.
---@field kind string
---@field title string
---@field description? string
---@field actions Naive.RequestAction[]

---@alias Naive.ItemStatus "running"|"completed"|"failed"|"declined"|"interrupted"

---@class Naive.ItemSnapshot
---@field id string Unique within the turn.
---@field kind string
---@field status Naive.ItemStatus
---@field title? string Required except for messages.
---@field data? table JSON-compatible metadata.
---@field text? string Replace output when present, preserve it when omitted.

---@class Naive.Run
---@field from_draft boolean Whether the submission came from the session draft.
---@field signal fun(self: Naive.Run, data: table) Send temporary JSON data to session.signal listeners.
---@field wants_title boolean Whether the first prompt can receive a native title.
---@field title fun(self: Naive.Run, text: string) Suggest a title after started, even after finish.
---@field item fun(self: Naive.Run, snapshot: Naive.ItemSnapshot)
---@field session integer Zero-based worker session index.
---@field progress fun(self: Naive.Run, key: string) Report progress without confirming delivery.
---@field activity fun(self: Naive.Run, key: string?) Set or clear temporary activity during a running turn.
---@field started fun(self: Naive.Run, native_id: string, native_turn_id?: string)
---@field delta fun(self: Naive.Run, item: string, text: string)
---@field final fun(self: Naive.Run, item: string, text: string)
---@field notice fun(self: Naive.Run, message: string)
---@field request fun(self: Naive.Run, spec: Naive.RequestSpec)
---@field resolved fun(self: Naive.Run, id: string)
---@field finish fun(self: Naive.Run, status: Naive.Outcome, reason?: string, duration_ms?: integer)
---@field directory fun(self: Naive.Run, path: string) Report the absolute directory where the agent works now, even after finish.
---@field background fun(self: Naive.Run, count: integer) Report work that outlives the turn, even after finish.
---@field context fun(self: Naive.Run, used: integer, limit: integer) Report the tokens in the conversation and in the model's window.
---@field options fun(self: Naive.Run, values: table<string, string>) Report active session option values from the backend, even after finish.

---@class Naive.HistoricalTurn
---@field native_turn_id? string Stable ID within the native conversation.
---@field duration_ms? integer Elapsed milliseconds for a finished turn, when known.
---@field prompt string
---@field items Naive.ItemSnapshot[]
---@field status Naive.Outcome
---@field error? string

---@class Naive.AgentIntegration
---@field refresh? boolean Reapply the integration after a workspace restart.
---@field server? { command: string, args: string[], env: table<string,string> } Private to the provider process.
---@field instructions? string

---@class Naive.Handlers
---@field initialize? fun(ready: fun())
---@field retire? fun() Release idle resources while outstanding turns finish on a retiring host.
---@field submit fun(run: Naive.Run, text: string, cwd: string, native_id: string?, options: table<string, string>, integration?: Naive.AgentIntegration)
---@field options? fun(publish: fun(options: Naive.OptionSpec[])) Called once when the connection is ready.
---@field history? fun(native_id: string, done: Naive.HistoryDone, cursor: string?, limit: integer, cwd: string?, follow: boolean) Optional provider reads for import, recovery, live follow and sync. Local history works with submit alone.
---@field steer? fun(run: Naive.Run, text: string, done: fun(error?: string))
---@field interrupt? fun(run: Naive.Run)
---@field respond? fun(run: Naive.Run, request_id: string, action_id: string, text?: string)

---@class Naive.WorkerExit
---@field code? integer Absent when a signal ended the program or it never started.
---@field stderr string The end of its error output.
---@field error? string Why the program could not start or had to stop.

---@class Naive.WorkerProcessOptions
---@field cwd? string
---@field env? table<string, string> Added to the inherited environment.
---@field on_message? fun(message: table) Each line of its output that holds a JSON object.
---@field on_line? fun(line: string) Receive plain text lines instead of JSON objects.
---@field on_exit fun(exit: Naive.WorkerExit)

---@class Naive.WorkerProcess
---@field send fun(self: Naive.WorkerProcess, message: table) Write one JSON object and a line break.
---@field close_after fun(self: Naive.WorkerProcess, ms: integer) Close stdin after a delay unless closed earlier.
---@field close fun(self: Naive.WorkerProcess) End its input and let it exit.
---@field kill fun(self: Naive.WorkerProcess) Stop it with its descendants. `on_exit` still runs.

---@class Naive.Worker
---@field after fun(ms: integer, callback: fun()): fun() Run callback once after a delay in milliseconds. Returns a cancel function.
---@field uuid fun(): string Generate a lowercase hyphenated UUIDv7 string.

---@class Naive.Backend
---@field program? string What `naive doctor` looks for. Defaults to the first word of `command`.
---@field command? string[]
---@field capabilities? {history?: boolean, interrupt?: boolean, steer?: boolean, respond?: boolean}
---@field connect fun(rpc: Naive.Rpc, flags: table<string, boolean>): Naive.Handlers
