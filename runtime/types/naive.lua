---@meta

-- Editor declarations for the host. These files are never loaded by Naive.

---@alias Naive.Status "new"|"saved"|"loading"|"sending"|"working"|"needs_input"|"done"|"interrupted"|"error"
---@alias Naive.Split "right"|"down"
---@alias Naive.SessionId integer One-based UI session ID.
---@alias Naive.Command "projects.pick"|"sessions.new"|"sessions.alternate"|"sessions.previous"|"sessions.next"|"prompt.insert"|"quit"|"turn.interrupt"|"transcript.up"|"transcript.down"|"transcript.follow"|"transcript.toggle_fold"|"transcript.previous_tool"|"transcript.next_tool"|"panels.left"|"panels.down"|"panels.up"|"panels.right"|"request.decline"
---@alias Naive.Mapping (fun())|Naive.Command

---@class Naive.Settings
---@field mapleader string
---@field backend string
---@field title_model? string
---@field inactive_dim? number
---@field which_key_delay? integer Milliseconds before a partial mapping shows its continuations.
---@field which_key_groups table<string, string>

---@class Naive.Keymap
---@field set fun(mode: "n", keys: string, action: Naive.Mapping, opts?: {desc?: string})
---@field del fun(mode: "n", keys: string)
---@field hint fun(action: Naive.Mapping): string?

---@class Naive.Project
---@field name string
---@field path string
---@field open? boolean
---@field terminal? Naive.Terminal

---@class Naive.Projects
---@field current fun(): string?
---@field list fun(done: fun(projects: Naive.Project[]))
---@field open fun(path: string)

---@class Naive.Session
---@field id Naive.SessionId
---@field active boolean
---@field title? string
---@field preview? string
---@field project string
---@field cwd string
---@field provider string
---@field status Naive.Status
---@field saved boolean

---@class Naive.SessionOption
---@field id string
---@field name string
---@field value string
---@field label string
---@field choices {id: string, label: string, detail: string}[]

---@class Naive.ActiveSession: Naive.Session
---@field options Naive.SessionOption[] Empty until the backend connects.
---@field conversation Naive.Conversation
---@field requests Naive.Request[]

---@class Naive.Sessions
---@field create fun(opts: {cwd: string})
---@field focus fun(id: Naive.SessionId)
---@field submit fun(id: Naive.SessionId)
---@field set_draft fun(id: Naive.SessionId, text: string)
---@field options fun(): Naive.SessionOption[] Options of the active session.
---@field set_option fun(id: string, value: string) Applies to the next prompt of the active session.

---Opaque handles. Pass them back to the host unchanged.
---@class Naive.Conversation
---@class Naive.Draft
---@class Naive.TerminalResource
---@class Naive.RequestHandle

---@class Naive.Request: Naive.RequestSpec
---@field turn integer
---@field description string
---@field responding boolean
---@field handle Naive.RequestHandle

---@class Naive.Requests
---@field list fun(): Naive.Request[]
---@field respond fun(item: Naive.Request, action: string)
---@field approve fun() Approve the first pending request once.
---@field decline fun()

---@class Naive.TerminalOptions
---@field cwd? string
---@field command? string[] Program followed by arguments. Empty starts the shell.
---@field split? Naive.Split

---@class Naive.Terminal: Naive.TerminalOptions
---@field cwd string
---@field command string[]
---@field resource Naive.TerminalResource

---@class Naive.Terminals
---@field list fun(): Naive.Terminal[]
---@field open fun(opts?: Naive.TerminalOptions)

---@class Naive.Window
---@field id integer
---@field resource Naive.Conversation|Naive.TerminalResource
---@field following? boolean
---@field zoomed boolean
---@field cursor? integer
---@field selection_start? integer

---@class Naive.Windows
---@field current fun(): Naive.Window?
---@field split fun(direction: Naive.Split)
---@field resize fun(amount: integer)
---@field close fun()
---@field swap fun()
---@field zoom fun()
---@field previous_turn fun()
---@field next_turn fun()
---@field select_turn fun()

---@class Naive.Backends
---@field register fun(id: string, module: string)
---@field setup fun(id: string, options: table<string, string>) Default option values for every session.

---@class Naive.Strings
---@field lower fun(text: string): string
---@field width fun(text: string): integer Terminal cells.

---@class Naive.Host
---@field g Naive.Settings
---@field keymap Naive.Keymap
---@field projects Naive.Projects
---@field sessions Naive.Sessions
---@field windows Naive.Windows
---@field terminals Naive.Terminals
---@field requests Naive.Requests
---@field backends Naive.Backends
---@field str Naive.Strings
---@field ui Naive.UI
---@field transcript Naive.Transcript
---@field notify fun(message: string)

---Backend workers have their own Lua state with only version and json.
---@class Naive.Worker
---@field version string
---@field json Naive.Json

---@type Naive.Host
naive = ...
