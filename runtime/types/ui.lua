---@meta

---@alias Naive.Style string A highlight group name.
---@alias Naive.Background string A highlight group with a background.
---@alias Naive.TextFormat "text"|"markdown"|"diff"
---@alias Naive.Id string|integer
---@alias Naive.Line string|Naive.Span[]|Naive.StyledLine
---@alias Naive.Lines string|Naive.Line[]
---@alias Naive.Component fun(ctx: Naive.Context): Naive.Node?
---@alias Naive.Root fun(ctx: Naive.Context): Naive.Node
---@alias Naive.KeyPreview fun(ctx: Naive.KeyContext): Naive.FloatView?

---@class Naive.Span
---@field text string Logical text for search and copy.
---@field display? string Visible UTF-8 replacement without controls. Requires nonempty text and occupies one document stop.
---@field style? Naive.Style
---@field background? Naive.Background Optional background highlight overriding only the cell background while keeping `style` foreground and modifiers.
---@field bold? boolean
---@field italic? boolean
---@field priority? number Higher-priority right-hand spans in `naive.ui.rows` stay visible longer on narrow rows.
---@field on_click? fun() Click action in workspace text.

---@alias Naive.TextRenderer fun(width: integer, height: integer): Naive.Line[]

---@class Naive.StyledLine
---@field extend? integer Extend the document background into the gutters and margins on both sides.
---@field suffix? Naive.Span|Naive.Span[] Visible after the final wrap when returned by document decoration.
---@field right? Naive.Span|Naive.Span[] Align at the right edge after the final wrap if the entire label fits.
---@field fill? Naive.Span Repeat a one-cell span between the suffix and the right label or edge.
---@field prefix? string Structural prefix on a logical Markdown line.
---@field prefix_spans? Naive.Span[] Styled parts of the structural prefix.
---@field continuation_span? Naive.Span Pass as the document continuation on wrapped rows.
---@field continuation? string Decoration after a soft break, independent of the first row prefix.
---@field rule? boolean A horizontal line sized by the reader.
---@field images? string[] Image source URLs reported by ui.html.
---@field image_alts? string[] Corresponding labels in logical HTML lines.
---@field heading? integer Level of the Markdown or HTML heading on this row, from 1 to 6.
---@field line? integer One-based source line index reported by naive.syntax.highlight.
---@field pixels? userdata Opaque pixel row from ui.image_rows.
---@field width? integer Width in cells of a row from ui.image_rows.
---@field graphics? {column: integer, pixels: userdata}[] Image strips at zero-based columns.
---@field redraw_after? integer Request another decoration pass after this many milliseconds.
---@field cells? {column: integer, width: integer, images: string[]}[] Shared by wrapped lines of an HTML table row with images.
---@field [integer] Naive.Span
---@field background? Naive.Background

---@alias Naive.DiffKind "file"|"header"|"hunk"|"added"|"removed"|"context"|"note"

---@class Naive.DiffLine
---@field text string
---@field kind Naive.DiffKind
---@field path? string
---@field old_line? integer
---@field new_line? integer

---@class Naive.DiffRow: Naive.StyledLine
---@field gutter? string Number and sign in a logical projection.
---@field body? string Original text without the sign.
---@field kind Naive.DiffKind
---@field old_line? integer
---@field new_line? integer
---@field source integer One-based logical line index.
---@field part integer One-based visual row within this source line.
---@field last boolean

---@alias Naive.Extent number Whole cells or a fraction strictly between 0 and 1.

---@class Naive.Size
---@field width? Naive.Extent
---@field height? Naive.Extent

---@class Naive.WindowSeparator
---@field x integer
---@field y integer
---@field width integer
---@field height integer

---@class Naive.Rect
---@field x? integer Zero-based column. Centered by default.
---@field y? integer Zero-based row. Centered by default.
---@field width Naive.Extent
---@field height Naive.Extent

---@class Naive.Node: Naive.Size
---@field resource? Naive.WindowResource
---@field id? integer
---@field text? Naive.Lines|Naive.TextRenderer
---@field kind "row"|"column"|"text"|"surface"|"document"|"input"|"split"|"overlay"|"windows"|"frame"|"rule"|"field"|"item"|"fold"|"image"|"responsive"
---@field key? string
---@field title? string

---@class Naive.Responsive: Naive.Node
---@field render fun(width: integer, height: integer): Naive.Node

---@class Naive.Children: Naive.Size
---@field [integer] Naive.Node

---@class Naive.LayoutSplit: Naive.Children
---@field key string
---@field direction? Naive.Split
---@field sizing? "cells"|"ratio" How to retain a resized divider.
---@field size? number First child's initial size in cells or a fraction.
---@field min_first? integer
---@field min_second? integer

---@class Naive.Stack: Naive.Children
---@field active? integer

---@class Naive.TextOptions: Naive.Size
---@field dim_with? string Key of a view in the workspace, or `win:key()` in a window. This text dims with it while another view has the focus. Styled lines and turn text only.
---@field context? "turn"|"turn_footer" Use turn_footer to size text below a conversation document to the returned lines.
---@field key? string
---@field title? string
---@field format? Naive.TextFormat|"shell"|"search"|"code" In a conversation projection. Plain text by default.
---@field language? string With `code`, a language or file extension.
---@field guide? Naive.Style In a conversation projection. Draw a line of this color beside the text.
---@field scroll? boolean
---@field wrap? boolean Floats only.
---@field offset? integer Rows hidden above the view. Floats only.
---@field from_end? boolean Start at the last row and count `offset` from there. Needs `wrap`. Floats only.
---@field on_click? fun(row: integer) One-based row. Floats only.
---@field on_scroll? fun(step: integer, at: Naive.Pointer) Floats only.

---@class Naive.Pointer Position inside a view, in cells.
---@field x number Distance from the left edge to the center of the cell.
---@field y number
---@field width integer Size of the view.
---@field height integer

---@class Naive.Image: Naive.Size
---@field thumbnail Naive.Thumbnail
---@field zoom? number Terminal pixels per pixel of the original file. Fits the view when omitted or without `ctx.cell`.
---@field x? number Image point at the center of the view, from 0 to 1. Used with `zoom`.
---@field y? number
---@field on_click? fun(row: integer) One-based image row.
---@field on_scroll? fun(step: integer, at: Naive.Pointer)
---@field on_drag? fun(columns: integer, rows: integer) Cells moved since the last call.

---@class Naive.Scroll: Naive.TextOptions
---@field key string
---@field text string

---@class Naive.ResourceView
---@field primary? Naive.Document
---@field floating boolean
---@field context Naive.Context
---@field zoomed? boolean Set by the bundled pane layout.
---@field cursor? integer
---@field following? boolean
---@field selection_start? integer
---@field id integer
---@field resource Naive.WindowResource
---@field focused boolean
---@field state table Per-window Lua state.
---@field uri string
---@field key fun(self: Naive.ResourceView, name: string): string Qualify a local widget key.
---@field width integer
---@field height integer

---@class Naive.WindowLeaf: Naive.ResourceView
---@field group string
---@field view fun(self: Naive.WindowLeaf, document?: Naive.Node): Naive.Node Render the provider once. Its renderer can bind one document of this resource.

---@alias Naive.WindowRenderer fun(win: Naive.WindowLeaf, visible: Naive.WindowLeaf[]): Naive.Node

---@class Naive.WindowsSpec: Naive.Size
---@field scope? table Shared identity for visible windows across groups.
---@field key string
---@field title? string
---@field resource Naive.WindowResource
---@field follow? boolean
---@field reveal? boolean Rebind this window to the specified resource on entry.
---@field render? Naive.WindowRenderer
---@field projection? Naive.TranscriptProjection

---@class Naive.InputFooter
---@field left? Naive.Line
---@field right? Naive.Line

---@class Naive.Input: Naive.Size
---@field key string
---@field title? string
---@field max_rows? integer Grow a modal draft in a column up to this many content rows.
---@field vim? boolean Enable modal multiline editing for a local field or a bound draft.
---@field buffer? Naive.Draft Mutually exclusive with initial.
---@field initial? string
---@field placeholder? string
---@field border? boolean
---@field background? Naive.Background
---@field padding? integer Columns inside each side.
---@field top? integer Blank rows above the text.
---@field bottom? integer Blank rows below the footer or text.
---@field margin_top? integer Blank rows outside the background.
---@field footer? fun(width: integer): Naive.InputFooter Width excludes borders and padding.
---@field label? string
---@field badge? Naive.Span
---@field hint? string
---@field insert_keys? table<string, fun(text: string)>
---@field conceal? fun(text: string): {start: integer, finish: integer, text?: string}[]? Modal drafts only. Display replacements with zero-based, end-exclusive byte offsets.
---@field on_submit fun(text: string): "consume"? Return "consume" to clear a handled draft.

---@class Naive.PaneBounds
---@field key? string
---@field x integer
---@field y integer
---@field width integer
---@field height integer
---@field focused boolean
---@field margin_top integer
---@field inset integer

---@class Naive.CompletionMenu
---@field attach fun(self: Naive.CompletionMenu, spec: {key: string, text?: string, active?: boolean, complete: fun(text: string): Naive.Completion[]?, (string|Naive.Line)?, on_accept: fun(text: string), insert_keys?: table<string, fun(text: string)>, on_submit?: fun(text: string): any}): {insert_keys?: table<string, fun(text: string)>, on_submit?: fun(text: string): any}
---@field move fun(self: Naive.CompletionMenu, step: integer)
---@field accept fun(self: Naive.CompletionMenu, index?: integer): boolean
---@field choices fun(self: Naive.CompletionMenu): Naive.Completion[]
---@field selected_index fun(self: Naive.CompletionMenu): integer
---@field close fun(self: Naive.CompletionMenu)

---@alias Naive.StatusZone "left"|"center"|"right"
---@alias Naive.StatusRenderer fun(ctx: Naive.StatusContext): Naive.Span[]|Naive.Span[][]|nil, number?
---@alias Naive.StatusItem string|Naive.StatusRenderer|Naive.StatusSpec
---@class Naive.StatusSpec
---@field render Naive.StatusRenderer
---@field priority? number
---@field section? string
---@field cond? fun(ctx: Naive.StatusContext): boolean

---@class Naive.StatusContext: Naive.Context
---@field scope? "workspace"
---@field panel? {title: string, terminal_id?: integer}
---@field notice? string
---@field terminal? Naive.Terminal
---@field repo? {branch?: string, added?: integer, removed?: integer, ahead?: integer}

---@class Naive.StatusOptions
---@field left? Naive.StatusItem[]
---@field center? Naive.StatusItem[]
---@field right? Naive.StatusItem[]
---@field separators? "powerline"|"none"|{left?: string, right?: string, item?: string}

---@class Naive.Statusline
---@field setup fun(opts?: Naive.StatusOptions)
---@field register fun(name: string, spec: Naive.StatusRenderer|Naive.StatusSpec)
---@field add fun(zone: Naive.StatusZone, item: Naive.StatusItem, opts?: {index?: integer, priority?: number})
---@field components table<string, Naive.StatusRenderer>
---@field render fun(ctx: Naive.Context, scope?: "workspace", header?: boolean): Naive.Node

---@class Naive.Context
---@field restore_group? string Restore focus when the layout mounts.
---@field width integer
---@field height integer
---@field active? Naive.SessionId
---@field session? Naive.ActiveSession
---@field sessions Naive.Session[]
---@field terminals Naive.Terminal[]
---@field draft? Naive.Draft
---@field draft_text? string
---@field following? boolean
---@field panels Naive.Node[]
---@field conversation_window? Naive.Window Last focused conversation window in this session.
---@field last_conversation? integer Last focused conversation window in this session.
---@field windows table<string, Naive.WindowResource> Tab resources by group key.
---@field focused_group? string Requested group for this frame, otherwise the focused window's group.
---@field selected table<string, Naive.WindowResource> Current resource by window key.
---@field reveal_conversation? boolean The bundled tab switcher requested the original conversation.
---@field surfaces {prompt?: integer}

---@class Naive.KeyContext
---@field visual boolean
---@field prefix string
---@field global boolean
---@field matches {keys: string, desc?: string}[]
---@field width integer
---@field height integer

---@class Naive.ConversationContext: Naive.Context
---@field window Naive.WindowLeaf
---@field session Naive.Session
---@field owns_draft boolean True in one visible copy of this session.
---@field statusline boolean Whether the workspace has a status line.
---@field history fun(opts?: {render?: Naive.TranscriptProjection, footer?: Naive.TranscriptFooter}): Naive.Node
---@field activity fun(opts?: {render?: Naive.TranscriptFooter, height?: integer}): Naive.Node?
---@field queued fun(): Naive.Node?
---@field requests fun(): Naive.Node?
---@field composer fun(): Naive.Node?

---@class Naive.Components
---@field leader? boolean Set false to remove bundled `<leader>` mappings.
---@field conversation? fun(ctx: Naive.ConversationContext, parts: Naive.Parts): Naive.Node
---@field header? Naive.Component|false
---@field tabs? Naive.Component|false
---@field sidebar? Naive.Component|false
---@field settled? Naive.Component|false Sessions that are settled, below the sidebar.
---@field transcript? (fun(ctx: Naive.Context, render: Naive.WindowRenderer): Naive.Node?)|false
---@field queued? Naive.Component|false
---@field requests? Naive.Component|false
---@field composer? Naive.Component|false
---@field statusline? (fun(ctx: Naive.Context, scope?: "workspace", header?: boolean): Naive.Node?)|false
---@field activity? Naive.TranscriptFooter|false
---@field which_key? Naive.KeyPreview|false

---@alias Naive.CellSize {width: integer, height: integer} Cell dimensions in pixels, each from 1 to 65535.

---@class Naive.FloatContext
---@field width integer Screen size.
---@field height integer
---@field text string Contents of the text field.
---@field mode "insert"|"normal"
---@field elapsed_ms integer Monotonic milliseconds since startup.
---@field cell? Naive.CellSize Pixels per cell of the terminal in use, if it draws images.

---@class Naive.FloatView: Naive.Rect
---@field anchor? "top-left"|"top-right"|"bottom-left"|"bottom-right" Offsets count inward from this corner.
---@field view Naive.Node Built from row, column, frame, rule, field and text.
---@field dim? boolean Darken the workspace behind a dialog. Defaults to true. Passive floats never do.
---@field background? Naive.Background Surface of the float. Defaults to `float`.

---@class Naive.FloatKeys Key sequences such as `gg`, `<C-n>`, `<CR>` or `<S-Tab>`.
---@field n? table<string, fun()>
---@field i? table<string, fun()>

---@class Naive.Float
---@field render fun(ctx: Naive.FloatContext): Naive.FloatView, integer?
---@field keys? Naive.FloatKeys
---@field text? string Initial contents of the text field.
---@field multiline? boolean Allow newlines in this dialog’s field.
---@field mode? "insert"|"normal" Insert by default.
---@field on_change? fun(text: string)
---@field on_close? fun() The user dismissed the float without one of its keys.

---@alias Naive.Border "none"|"single"|"rounded"|"double"

---@class Naive.Frame: Naive.Size
---@field [1] Naive.Node
---@field title? Naive.Line
---@field status? Naive.Line Right end of the title row.
---@field footer? Naive.Line
---@field style? Naive.Style Color of the border.
---@field border? Naive.Border Defaults to `none`, which keeps the labels and leaves the border cells blank.

---@class Naive.FrameNode: Naive.Node
---@field status? Naive.Line
---@field footer? Naive.Line
---@field border? Naive.Border

---@alias Naive.CardHint [string, string] A key and what it does.

---@class Naive.CardLabels
---@field [1] Naive.Node
---@field title? Naive.Line
---@field status? Naive.Line Right end of the title row.
---@field hints? Naive.CardHint[] The last one stays at the right edge, so put the way out there.
---@field footer? Naive.Line Replaces the hints.
---@field margin? integer Cells before the title and hints. Defaults to 2.
---@field inset? boolean Align the contents with the title. Otherwise they start at the second cell.
---@field border? Naive.Border Defaults to `ui.card.border`.

---@class Naive.Card: Naive.CardLabels
---@field width integer Cells the card occupies.
---@field height? integer
---@field pad? integer|[integer, integer] Blank rows above the title and below the hints, or one count for each. Defaults to 0.
---@field gap? integer Blank rows below the title and above the hints. Defaults to 0.

---@class Naive.CardFloat: Naive.CardLabels
---@field rows integer Rows of the contents.
---@field scroll? boolean The contents scroll, so keep the blank rows when they overflow.
---@field width Naive.Extent
---@field max_height? Naive.Extent
---@field x? integer
---@field y? integer
---@field anchor? "top-left"|"top-right"|"bottom-left"|"bottom-right"
---@field dim? boolean
---@field background? Naive.Background

---@class Naive.CardFloatView: Naive.FloatView
---@field rows integer Rows left for the contents.
---@field view Naive.FrameNode

---@class Naive.CardBuilder
---@field border Naive.Border Default for every card. Starts as `none`.
---@field float fun(ctx: {width: integer, height: integer}, spec: Naive.CardFloat): Naive.CardFloatView Fit a card to its rows.
---@overload fun(spec: Naive.Card): Naive.FrameNode A frame, or a column around it when padded.

---@class Naive.Field: Naive.Size
---@field placeholder? string

---@class Naive.PreviewSize
---@field width integer
---@field height integer

---@class Naive.SelectAction<T>
---@field key string Binding in both picker modes.
---@field desc string Short label shown in the footer.
---@field run fun(item: T) Handles the selection instead of the default callback.

---@class Naive.SelectOptions<T>
---@field header? string
---@field prompt? string
---@field placeholder? string
---@field action? string What Enter does.
---@field actions? Naive.SelectAction<T>[] Additional choices in footer order.
---@field empty? string
---@field format_item? fun(item: T): string, string?, (boolean|Naive.Span)? Label, detail and marker. A span replaces the bundled dot.
---@field search_detail? boolean Match the detail as well as the label.
---@field paths? boolean Tune fuzzy scoring for file paths.
---@field preset? Naive.PickerPreset A name in picker.presets or a layout function.
---@field max_width? integer Column limit for the bundled layouts, margins included.
---@field max_height? integer Row limit for the bundled layouts, margins included.
---@field expanded? boolean Put details below labels and default to the wide preset.
---@field on_move? fun(item: T) The cursor reached another item.
---@field on_empty? fun() Filtering removed the last match.
---@field filter? fun(items: T[], query: string): T[]? Return nil for the fuzzy matcher.
---@field preview? fun(item: T, size: Naive.PreviewSize): Naive.Lines
---@field preview_end? boolean Show the end of the preview first.
---@field start_on_marked? boolean Without a filter, select the marked row instead of the first one.
---@field keep_open? boolean Stay until the action succeeds, so a failed one can be corrected.
---@field keys? Naive.PickerKeys Added to the defaults. False removes a key.

---@alias Naive.PickerAction fun(picker: Naive.Picker)
---@alias Naive.PickerKeyMap table<string, string|Naive.PickerAction|false>

---@class Naive.PickerKeys
---@field n? Naive.PickerKeyMap
---@field i? Naive.PickerKeyMap

---@alias Naive.PickerPreset "select"|"dropdown"|"wide"|"ivy"|"corner"|string|fun(ctx: Naive.PickerContext): Naive.PickerLayout

---@class Naive.PickerContext: Naive.FloatContext
---@field preset? Naive.PickerPreset
---@field content_width integer Columns that show the title and the longest row in full.
---@field details boolean Some rows have a detail.
---@field total integer Rows before filtering.
---@field loading boolean
---@field preview boolean The picker can show a preview.
---@field max_width? integer Column limit for the bundled layouts, margins included.
---@field max_height? integer Row limit for the bundled layouts, margins included.
---@field expanded boolean The picker requests two lines per item.

---@class Naive.PickerLayout: Naive.Rect
---@field preview? "right"|"below"
---@field preview_size? Naive.Extent Columns, rows or a fraction of the picker, margins included.
---@field pad? integer Blank rows at the top and bottom, taken from the height. Adds one above the hints. Defaults to 0.
---@field anchor? "top-left"|"top-right"|"bottom-left"|"bottom-right"
---@field dim? boolean Darken the workspace. Defaults to true.
---@field background? Naive.Background Defaults to `float`.
---@field stacked? boolean Put details below labels. Defaults to ctx.expanded.
---@field details? boolean Show details beside labels in lists narrower than 46 columns.

---@class Naive.Highlight
---@field fg? string
---@field bg? string
---@field link? string
---@field bold? boolean
---@field italic? boolean
---@field underline? boolean
---@field strikethrough? boolean
---@field reverse? boolean
---@field dim? boolean False keeps the background in panels without focus.

---@class Naive.Highlights
---@field defaults fun(groups: table<string, Naive.Highlight>)
---@field get fun(name: string): Naive.Highlight?
---@field command fun(name?: string)

---@class Naive.Color
---@field blend fun(fg: string, bg: string, amount: number): string
---@field lighten fun(hex: string, amount: number): string
---@field darken fun(hex: string, amount: number): string

---@class Naive.NotificationOptions: Naive.Size
---@field kind? "info"|"loading"|"success"|"error"
---@field duration? integer Milliseconds until dismissal. Zero keeps the toast open.

---@class Naive.Notification
---@field update fun(self: Naive.Notification, content: string|Naive.Node, opts?: Naive.NotificationOptions)
---@field close fun(self: Naive.Notification)

---@class Naive.PromptOptions
---@field on_change? fun(text: string) Runs after each edit.
---@field view? fun(ctx: Naive.FloatContext, field: Naive.Node): Naive.FloatView Replace the dialog around the field.

---@class Naive.PassiveContext
---@field width integer
---@field height integer
---@field elapsed_ms integer Monotonic time since workspace startup.
---@field dialog boolean Whether a dialog owns focus.
---@field keys? Naive.KeyContext Pending mapping after the preview delay.

---@class Naive.PassiveFloat
---@field focusable false
---@field render fun(ctx: Naive.PassiveContext): Naive.FloatView?, integer? Return a view and optional redraw delay in milliseconds.

---@class Naive.StaticFloat: Naive.FloatView
---@field focusable? boolean

---@class Naive.MarkdownMedia
---@field id? string|integer Unique nonempty key echoed in pos.media.
---@field url? string Resolved image or link destination. Required without offset.
---@field offset? integer Exact exclusive byte end in the full input. Required without url.
---@field width_px integer Positive source width.
---@field height_px integer Positive source height.
---@field max_columns? integer 1 to 1000, default 1000.
---@field max_rows? integer 1 to 1000, default 10.
---@field action? string Destination on the image rectangle.

---@class Naive.MediaSlot
---@field id? string|integer
---@field column integer Zero-based inner column.
---@field width integer Fitted columns.
---@field height integer Fitted rows.
---@field row integer One-based strip.

---@class Naive.DocumentRowPosition: Naive.DocumentPosition
---@field media? Naive.MediaSlot[] Fitted strips for media lines and Markdown, including adjacent table cells.
---@field row_index? integer One-based visual row within a media line.

---@class Naive.DocumentDisplayRow: Naive.DocumentRowPosition
---@field first boolean First row of the item, including padding and virtual lines but excluding the gap.
---@field last boolean Last row of the item, including padding and virtual lines.
---@field wrapped boolean Continuation of a wrapped source line.
---@field folded boolean Current fold state of the item in this reader.
---@field padding? "top"|"bottom" Present on padding rows only.
---@field virtual? "above"|"below" Present on virtual lines only.

---@class Naive.DocumentGutter
---@field side "left"|"right"
---@field width integer Requested columns.
---@field render fun(row: Naive.DocumentDisplayRow, width: integer, text_width: integer): Naive.Span|Naive.Span[]|nil Called for each visible row of a nonempty column.

---@class Naive.ReadingPosition
---@field turn integer One-based turn number.
---@field item integer One-based source item or zero for the prompt.
---@field offset integer Byte offset in the source item.

---@alias Naive.DocumentDecorator fun(pos: Naive.DocumentDisplayRow, width: integer, cell: {width: integer, height: integer}?): Naive.StyledLine?

---@class Naive.DocumentMount: Naive.Size
---@field on_present? fun() Called after successful composition.
---@field on_hidden? fun() Called when the last visible mount of this buffer leaves the layout.
---@field position? fun(item: string, byte: integer): Naive.ReadingPosition? Translate the top of a conversation document to storage.
---@field restore? fun(saved: Naive.ReadingPosition): table?, boolean? Navigate on initial mount or defer with nil, true.
---@field margin? integer Symmetric horizontal inset outside the gutters.
---@field gutters? Naive.DocumentGutter[] Fixed columns on either side, allocated from the outer edges inward.
---@field prepare? fun(widths: integer[], draw: function, views: {key: string, height: integer}[]) Called once per shared callback before mounting readers.
---@field background? string Highlight for the document and its margins. Defaults to panel.
---@field layout_key? fun(cursor: Naive.DocumentPosition?, anchor: Naive.DocumentPosition?, following: boolean, explicit: boolean): string? Recompose surrounding widgets when this key changes.
---@field load? fun(item: string, backward: boolean, count: integer, offset?: integer) Replace requested pages in a deferred range.
---@field search_pages? fun(from: Naive.DocumentPosition, backward?: boolean, selection?: boolean): (fun(): Naive.DocumentItem[]?, boolean, function)? Pages in search order, wrap flag and callback to include a matching page.
---@field search_folds? fun(): table<string,boolean>, table<string,string> Fold states to search and parent by item ID.
---@field cursorline? boolean|string Highlight the current display row while this reader has the focus. True uses the `cursorline` group and a string names another. Defaults to false.
---@field home? string Item that the cursor goes to on the first frame, when it changes and when the reader loses the focus. While the item is hidden the cursor stays, and moves once it appears in an unfocused reader.
---@field on_move? fun(item?: string) Action after the cursor of the focused reader reaches another item. Gets nil when the reader loses the focus or leaves the layout.
---@field on_link? fun(destination: string, row: Naive.DocumentRowPosition, column: integer) Handles clicks on inline destinations.
---@field follow? boolean
---@field filter? fun(item: string): boolean Include this item and consider its children. Replace the function when visibility changes.
---@field navigate? {from?: Naive.Document, follow?: boolean, item?: string, top_offset?: integer, folds?: table<string, boolean>, reset?: boolean} One request per table identity.
---@field decorate? Naive.DocumentDecorator
---@field export_lines? fun(lines: {item: string, line: string, text: string}[]): string?
---@field activate_on_click? boolean Invoke the normal Enter item callback on click.
---@field focus_on_click? boolean Set to false so that a click never moves the focus or the cursor, with or without that callback. Defaults to true.
---@field key string
---@field buffer Naive.Document
---@field title? string

---@class Naive.UI
---@field selection Naive.Topic<Naive.SelectionEvent>
---@field demand fun(opts?: {equals?: function}): Naive.Observable<any>, fun(value: any)
---@field loader fun(load: fun(key: string|integer, value: any), limit?: integer): (fun(key: string|integer, value?: any)), (fun(key: string|integer): boolean)
---@field redraw fun() Schedule a frame when an action changes state read by a Lua renderer.
---@field document fun(spec: Naive.DocumentMount): Naive.Node
---@field document_state fun(key?: string|integer|Naive.ReaderId): {key: string, window?: integer, buffer: Naive.Document, focused: boolean, follow: boolean, explicit: boolean, top_index?: integer, cursor?: Naive.DocumentPosition, anchor?: Naive.DocumentPosition, top?: Naive.DocumentPosition, width: integer, height: integer, rows: integer}?
---@field document_row fun(reader: string|Naive.ReaderId, target: string|Naive.DocumentPosition): {x: integer, y: integer, width: integer}?
---@field pane_bounds fun(key?: string): Naive.PaneBounds?
---@field draft_cursor fun(): integer?
---@field ansi fun(text: string, width?: integer): Naive.StyledLine[]
---@field completion {new: fun(opts?: {max_rows?: integer}): Naive.CompletionMenu}
---@field document_action fun(reader: string|Naive.ReaderId, run: fun(ctx: Naive.DocumentAction)): boolean, "stale"? Act on a reader from outside its mappings. False if it is not on screen or, with "stale", if it changed since the last frame.
---@field parts fun(entries: table[]): Naive.Parts
---@field cells fun(value: Naive.Extent, available: integer): integer
---@field compose Naive.Root
---@field window_tab fun(ctx: Naive.Context, window: Naive.Node): Naive.Node
---@field highlight Naive.Highlights
---@field color Naive.Color
---@field root (fun(): Naive.Root)|(fun(render: Naive.Root, provider?: Naive.LayoutProvider))
---@field layout_owner? Naive.LayoutProvider
---@field overlay fun(spec: Naive.Children): Naive.Node Base and floating child in paint order.
---@field responsive fun(render: fun(width: integer, height: integer): Naive.Node): Naive.Responsive
---@field split fun(spec: Naive.LayoutSplit): Naive.Node
---@field row fun(spec: Naive.Children): Naive.Node
---@field column fun(spec: Naive.Children): Naive.Node
---@field stack fun(spec: Naive.Stack): Naive.Node
---@field span fun(text: string, style?: Naive.Style, bold?: boolean): Naive.Span
---@field text fun(text: Naive.Lines|Naive.TextRenderer|Naive.TranscriptFooter, opts?: Naive.TextOptions): Naive.Node
---@field image_rows (fun(thumbnail: Naive.Thumbnail, slot: Naive.MediaSlot, cell?: Naive.CellSize): Naive.StyledLine[])|(fun(thumbnail: Naive.Thumbnail, columns: integer, rows: integer, cell?: Naive.CellSize): Naive.StyledLine[]) Sample a slot exactly or fit within bounds.
---@field html fun(html: string, width: integer?, opts?: {logical?: boolean}): Naive.StyledLine[] Render local HTML without fetching resources.
---@field markdown fun(text: string, width: integer?, opts?: {bold?: boolean, styles?: table<string, Naive.Style>, logical?: boolean, actions?: Naive.TranscriptAction[]}): Naive.StyledLine[]
---@field code fun(text: string, language?: string, width?: integer): Naive.StyledLine[]
---@field diff fun(patch: string|Naive.DiffLine[], width: integer?, opts?: {path?: string, language?: string, numbers?: boolean, logical?: boolean}): Naive.DiffRow[]
---@field scroll fun(spec: Naive.Scroll): Naive.Node
---@field input (fun(spec: Naive.Input): Naive.Node)|(fun(prompt: string, initial?: string, opts?: Naive.PromptOptions): string?)
---@field surface fun(id: integer, opts?: Naive.Size): Naive.Node
---@field item fun(item: Naive.TranscriptItem): Naive.Node
---@field fold fun(spec: Naive.Fold): Naive.Node
---@field window_separators fun(rects: Naive.WindowSeparator[], focused: Naive.WindowSeparator?): Naive.Line[][] `focused` is the rectangle of the focused window, when it is visible.
---@field windows fun(spec: Naive.WindowsSpec): Naive.Node Mount one window at a stable client-wide key.
---@field command_line fun(complete: fun(text: string): Naive.Completion[], string?)
---@field float (fun(spec: Naive.PassiveFloat): fun())|(fun(spec: Naive.StaticFloat): (fun())?)|(fun(spec: Naive.Float)) Passive floats return a removal function.
---@field close fun() Close the dialog.
---@field is_open fun(spec: Naive.Float): boolean Whether this dialog is still on screen.
---@field frame fun(spec: Naive.Frame): Naive.FrameNode
---@field card Naive.CardBuilder A borderless surface, as a node or a sized float.
---@field image fun(spec: Naive.Image): Naive.Node Float only.
---@field rule fun(): Naive.Node
---@field field fun(spec: Naive.Field): Naive.Node
local ui = {}

---Frame-local row handles for a named or focused document. Use document_state for logical positions.
---@param list? string
---@return {list: string, id?: Naive.Id, anchor?: Naive.Id}?
function ui.cursor(list) end

---Focus a document and select a displayed row on the next draw.
---@param list string
---@param id Naive.Id
---@param anchor? Naive.Id Select from this item. Omit it to end a selection.
function ui.set_cursor(list, id, anchor) end

---@generic T
---@param items T[]|fun(done: fun(items: T[]))
---@param opts? Naive.SelectOptions<T>
---@param choose? fun(item: T?)
---@return T?
function ui.select(items, opts, choose) end

---@class Naive.TranscriptItem
---@field foldable boolean
---@field id string
---@field kind string
---@field title string
---@field status Naive.ItemStatus
---@field data? table Prompt metadata can include origin, previous_provider and provider at a conversation boundary.

---@class Naive.TranscriptView
---@field columns? integer Shared body width inside the document margins.
---@field live_preview boolean True for the folded tool at the end of an active turn.
---@field expanded boolean
---@field width integer

---@alias Naive.TranscriptRenderer fun(item: Naive.TranscriptItem, view: Naive.TranscriptView): {summary: Naive.Line}

---@class Naive.ToolBody
---@field format Naive.TextFormat|"shell"|"search"|"code"|"image"
---@field thumbnail? Naive.Thumbnail Required for images.
---@field value? string Action for a click on the image.
---@field images? {offset?: integer, url?: string, thumbnail: Naive.Thumbnail, value?: string}[] Match by offset or URL. Unmatched and unreferenced previews follow the message.
---@field columns? integer Maximum image width in cells.
---@field rows? integer Maximum image height in cells.
---@field language? string For code, a language or file extension.

---@alias Naive.BodyRenderer fun(item: Naive.TranscriptItem, view: Naive.TranscriptView): Naive.ToolBody?

---@class Naive.ItemView
---@field width integer
---@field session Naive.SessionId
---@field text fun(): string Copy the text of the item.

---Blocks that take the place of an item. `nil` draws it as usual.
---@alias Naive.ItemRenderer fun(item: Naive.TranscriptItem, view: Naive.ItemView): Naive.Node[]?

---@class Naive.MessageStyle
---@field background? Naive.Background
---@field prefix? Naive.Span First line only. Continuations align with the text.
---@field margin? integer Columns outside each side.
---@field padding? integer Columns inside each side.
---@field top? integer Rows inside the background.
---@field bottom? integer Rows inside the background.
---@field before? integer Rows before the block.
---@field after? integer Rows after the block.

---@class Naive.Spinner
---@field interval integer Milliseconds per frame, at least 16.
---@field frames Naive.Line[] A single frame stays still.

---@class Naive.Fold
---@field key string Unique within a turn or group.
---@field summary Naive.Line
---@field children Naive.Node[]

---@class Naive.TranscriptTurn
---@field uuid? string Stable UUID for a saved turn.
---@field notice? string
---@field duration_ms? integer Elapsed milliseconds for a finished turn, when known.
---@field session Naive.SessionId
---@field index integer
---@field prompt Naive.TranscriptItem
---@field items Naive.TranscriptItem[]
---@field requests? Naive.Request[] Only for a turn in progress.
---@field status "queued"|"sending"|"working"|"done"|"interrupted"|"error"
---@field progress? string Delivery progress key until the agent confirms the prompt or follow-up.
---@field activity? string Temporary activity key during a running turn.
---@field error? string

---@class Naive.TranscriptGroupProjection
---@field join fun(prev: Naive.TranscriptTurn, next: Naive.TranscriptTurn): boolean
---@field render fun(turns: Naive.TranscriptTurn[], view: {window: integer, width: integer}): Naive.Node[]

---@alias Naive.TranscriptProjection (fun(turn: Naive.TranscriptTurn, view: {window: integer, width: integer}): Naive.Node[])|Naive.TranscriptGroupProjection

---@class Naive.TranscriptFooterContext
---@field duration_ms? integer Elapsed milliseconds for a finished turn, when known.
---@field sessions? Naive.Session[] Workspace snapshot when rendered via ctx.history or ctx.activity.
---@field window integer
---@field window_state? table Per-window state table when rendered via history.
---@field session Naive.SessionId
---@field width integer
---@field height integer Available rows in the history footer or live text area.
---@field status "queued"|"sending"|"working"|"done"|"interrupted"|"error"
---@field progress? string
---@field activity? string
---@field error? string
---@field waiting boolean The turn has pending requests.
---@field follow? fun() Return this window to live output. Absent while the latest row is visible.
---@field latest_item fun(kind: string): integer, string?, integer? During draw, get the latest turn token, last matching item ID and text byte count.
---@field interrupt? fun() Interrupt the displayed turn if it is still active.
---@field mode "normal"|"insert"|"terminal"
---@field vim boolean A modal input has focus.
---@field elapsed_ms integer Time since this turn first appeared in the current view.

---@alias Naive.TranscriptFooter fun(ctx: Naive.TranscriptFooterContext): Naive.Line[]?, integer?

---@class Naive.TranscriptAction
---@field first integer First source byte, one-based.
---@field last integer Last source byte, inclusive.
---@field value string
---@field underline? boolean

---@class Naive.TranscriptMarkdownBlock
---@field id string Stable document item ID.
---@field kind Naive.MarkdownKind
---@field start_byte integer Zero-based start.
---@field end_byte integer Exclusive end.
---@field block userdata Opaque prepared block.
---@field source fun(): string Original Markdown for this block.

---@class Naive.MarkdownOverride: Naive.DocumentItem
---@field images? table<string|integer, Naive.Thumbnail> Thumbnails keyed by media ID, local to this replacement.

---@alias Naive.MarkdownRenderer fun(block: Naive.TranscriptMarkdownBlock, ctx: Naive.ItemView): Naive.MarkdownOverride?

---@class Naive.Transcript
---@field actions? fun(kind: "message"|"prompt", text: string): Naive.TranscriptAction[]
---@field on_click? fun(value: string)
---@field footer? Naive.TranscriptFooter Fixed rows and optional delay until the next redraw in milliseconds.
---@field render Naive.TranscriptProjection
---@field views { full: Naive.TranscriptProjection, compact: Naive.TranscriptProjection, summary: Naive.TranscriptProjection, minimal: Naive.TranscriptProjection }
---@field version fun(render: Naive.TranscriptProjection): integer, boolean Current projection version and whether the renderer differs from the built-in full view.
---@field invalidate fun() Refresh all projections after changing a captured value.
---@field progress table<string, Naive.Line> Activity labels by progress key. Omit a key to hide its label.
---@field spinner? Naive.Spinner Shown during a turn. Set to nil to hide it.
---@field blocks {prompt: Naive.MessageStyle, message: Naive.MessageStyle}
---@field markdown table<Naive.MarkdownKind, Naive.MarkdownRenderer> Return nil to keep the prepared block. A failed override keeps it with a warning.
---@field gutter integer Columns on each side of tools and thinking blocks.
---@field register fun(kind: string, render: Naive.TranscriptRenderer): Naive.TranscriptRenderer?
---@field renderers table<string, Naive.TranscriptRenderer>
---@field items table<string, Naive.ItemRenderer> Compose the items of a kind from blocks.
---@field origins table<string, Naive.ItemRenderer> Compose the prompts that plugins send, by the kind of their origin.
---@field bodies table<string, Naive.BodyRenderer> Select a tool body format by kind.
---@field formats table<string, Naive.TextFormat> By kind. Prompts use `prompt`.
