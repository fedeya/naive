---@meta

---@alias Naive.Style "text"|"muted"|"accent"|"info"|"warning"
---@alias Naive.Id string|integer
---@alias Naive.Line string|Naive.Span[]
---@alias Naive.Lines string|Naive.Line[]
---@alias Naive.Component fun(ctx: Naive.Context): Naive.Node?
---@alias Naive.Root fun(ctx: Naive.Context): Naive.Node
---@alias Naive.KeyPreview fun(ctx: Naive.KeyContext): Naive.Overlay?

---@class Naive.Span
---@field text string
---@field style? Naive.Style

---@class Naive.Size
---@field width? integer
---@field height? integer

---@class Naive.Rect
---@field x integer Zero-based column.
---@field y integer Zero-based row.
---@field width integer
---@field height integer

---@class Naive.Node: Naive.Size
---@field id? integer
---@field text? string
---@field kind "row"|"column"|"text"|"surface"|"list"|"input"|"window"
---@field key? string
---@field title? string

---@class Naive.Children: Naive.Size
---@field [integer] Naive.Node

---@class Naive.Stack: Naive.Children
---@field active? integer

---@class Naive.TextOptions: Naive.Size
---@field key? string
---@field title? string
---@field scroll? boolean

---@class Naive.Scroll: Naive.TextOptions
---@field key string
---@field text string

---@class Naive.WindowSpec: Naive.Size
---@field key string
---@field title? string
---@field resource Naive.Conversation|Naive.TerminalResource
---@field follow? boolean

---@class Naive.Input: Naive.Size
---@field key string
---@field title? string
---@field max_rows? integer Grow a modal draft in a column up to this many content rows.
---@field vim? boolean Enable modal multiline editing for a draft.
---@field buffer? Naive.Draft Mutually exclusive with initial.
---@field initial? string
---@field placeholder? string
---@field border? boolean
---@field label? string
---@field badge? Naive.Span
---@field hint? string
---@field insert_keys? table<string, fun(text: string)>
---@field on_submit fun(text: string)

---@class Naive.RowState
---@field selected boolean
---@field active boolean
---@field focused boolean
---@field width integer

---@class Naive.List<T>: Naive.Size
---@field key string
---@field title? string
---@field heading? string
---@field button? string
---@field on_button? fun()
---@field row_height? integer
---@field active? Naive.Id
---@field follow_active? boolean
---@field items T[] Each item needs a unique string or integer id.
---@field render fun(item: T, state: Naive.RowState): Naive.Lines
---@field on_activate fun(item: T)

---@class Naive.Context
---@field width integer
---@field height integer
---@field active? Naive.SessionId
---@field session? Naive.ActiveSession
---@field sessions Naive.Session[]
---@field terminals Naive.Terminal[]
---@field draft? Naive.Draft
---@field following? boolean
---@field panels Naive.Node[]
---@field surfaces {header: integer, statusline: integer, transcript: integer, prompt?: integer}

---@class Naive.KeyContext
---@field prefix string
---@field matches {keys: string, desc?: string}[]
---@field width integer
---@field height integer

---@class Naive.Overlay
---@field title? string
---@field lines Naive.Lines

---@class Naive.Components
---@field header? Naive.Component|false
---@field sidebar? Naive.Component|false
---@field transcript? Naive.Component|false
---@field requests? Naive.Component|false
---@field composer? Naive.Component|false
---@field statusline? Naive.Component|false
---@field which_key? Naive.KeyPreview|false

---@class Naive.PickerContext
---@field width integer
---@field height integer
---@field count integer Filtered results.
---@field header string
---@field prompt string

---@class Naive.PickerLabels
---@field header? string
---@field prompt? string
---@field placeholder? string
---@field action? string
---@field empty? string
---@field start_on_marked? boolean Without a filter, select the marked row instead of the first one.

---@class Naive.Choice
---@field label string
---@field detail? string
---@field marked? boolean

---@class Naive.Picker: Naive.PickerLabels
---@field rows fun(query: string): Naive.Choice[]
---@field choose fun(index?: integer) One-based visible index, nil on dismissal.

---@class Naive.SelectOptions<T>: Naive.PickerLabels
---@field format_item? fun(item: T): string, string?, boolean?
---@field filter? fun(items: T[], query: string): T[]

---@class Naive.UI
---@field panel fun(spec: {title: string, text: string}): integer
---@field root (fun(): Naive.Root)|(fun(render: Naive.Root))
---@field row fun(spec: Naive.Children): Naive.Node
---@field column fun(spec: Naive.Children): Naive.Node
---@field stack fun(spec: Naive.Stack): Naive.Node
---@field span fun(text: string, style?: Naive.Style): Naive.Span
---@field text fun(text: string, opts?: Naive.TextOptions): Naive.Node
---@field scroll fun(spec: Naive.Scroll): Naive.Node
---@field input fun(spec: Naive.Input): Naive.Node
---@field surface fun(id: integer, opts?: Naive.Size): Naive.Node
---@field window fun(spec: Naive.WindowSpec): Naive.Node
---@field picker fun(spec: Naive.Picker)
---@field picker_layout fun(ctx: Naive.PickerContext): Naive.Rect
---@field key_preview? Naive.KeyPreview
local ui = {}

---@generic T
---@param spec Naive.List<T>
---@return Naive.Node
function ui.list(spec) end

---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts Naive.SelectOptions<T>?
---@param choose fun(item: T?)
function ui.select(items, opts, choose) end

---@class Naive.TranscriptItem
---@field id string
---@field kind string
---@field title string
---@field status Naive.ItemStatus
---@field data? table

---@class Naive.TranscriptView
---@field expanded boolean
---@field width integer

---@alias Naive.TranscriptRenderer fun(item: Naive.TranscriptItem, view: Naive.TranscriptView): {summary: Naive.Line}

---@class Naive.Transcript
---@field register fun(kind: string, render: Naive.TranscriptRenderer): Naive.TranscriptRenderer?
---@field renderers table<string, Naive.TranscriptRenderer>
