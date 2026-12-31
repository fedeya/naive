//! Lua owns layout and content. Only visible rows and stable action keys reach the frontend.
use std::collections::{HashMap, HashSet};

use mlua::{AnyUserData, Error, Function, Lua, LuaSerdeExt, Result, Table, UserData, Value};

use naive_client::{
    AdvertisedTurn, AgentEvent, App, Change, Command, History, InputAction, Item, ItemId,
    ItemStatus, LastResult, LayoutSlot, LiveTerminal, Msg, OptionSpec, Outcome, PanelId, PanelKey,
    ResourceId, RunId, Session, Setup, SplitSize, Status, Turn,
};
use naive_ui::{
    Bounds, DraftCursor, Extent, FloatView, InputView, Node, Pane, Span, View, Workspace,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::Runtime;
use crate::runtime::{FrameState, Terminals, rendering};

mod text;
use text::TextSpec;
mod input;
mod lines;
mod transcript;
use crate::document::Mount;
use input::{InputActions, InputSpec};
pub(crate) use lines::{display, placements};
pub(crate) use lines::{item_key, line, lines};

mod resource;
pub(super) use resource::Resource;

struct TerminalContext<'a> {
    lua: &'a Lua,
    previous: Option<Terminals>,
}

impl Drop for TerminalContext<'_> {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            self.lua.set_app_data(previous);
        } else {
            self.lua.remove_app_data::<Terminals>();
        }
    }
}

/// Keep the reply destination independent of mutable Lua presentation fields.
pub(super) struct RequestTarget {
    pub run: RunId,
    pub id: String,
}

impl UserData for RequestTarget {}

fn window_snapshot(
    lua: &Lua,
    app: &App,
    id: PanelId,
    view: &naive_client::ViewState,
) -> Result<Table> {
    let snapshot = lua.create_table()?;
    snapshot.set("id", id.get())?;
    snapshot.set("resource", Resource::get(lua, app, view.resource)?)?;
    if matches!(view.resource, ResourceId::Conversation(_)) {
        snapshot.set("following", view.anchor.is_none())?;
        snapshot.set("saved_turn", view.anchor.map(|a| a.turn + 1))?;
    }
    snapshot.set("floating", view.floating)?;
    Ok(snapshot)
}

/// The pending requests of a turn. The index matches the one Lua sees.
fn request_list(lua: &Lua, turn: &Turn, index: usize) -> Result<Table> {
    let items = lua.create_table()?;
    for request in &turn.requests {
        let item = lua.create_table()?;
        item.set(
            "handle",
            RequestTarget {
                run: turn.id,
                id: request.id.clone(),
            },
        )?;
        item.set("id", request.id.as_str())?;
        item.set("session", turn.id.session.index() + 1)?;
        item.set("turn", index)?;
        item.set("kind", request.kind.as_str())?;
        if !request.data.is_null() {
            item.set("data", lua.to_value(&request.data)?)?;
        }
        item.set("title", request.title.as_str())?;
        item.set("description", request.description.as_str())?;
        item.set("responding", request.responding)?;
        let actions = lua.create_table()?;
        for action in &request.actions {
            let choice = lua.create_table()?;
            choice.set("id", action.id.as_str())?;
            choice.set("label", action.label.as_str())?;
            choice.set("detail", action.detail.as_deref())?;
            actions.raw_push(choice)?;
        }
        item.set("actions", actions)?;
        items.raw_push(item)?;
    }
    Ok(items)
}

#[derive(Default)]
pub(crate) struct Scene {
    /// Multiple callbacks can invalidate the layout before the host draws it.
    pub(super) revision: u64,
    focus: Option<bool>,
    size: Option<(u16, u16)>,
    cursor: DraftCursor,
    terminal_revision: u64,
    covered: Option<u64>,
    setup_seconds: Option<u64>,
    pub(super) requests: Option<Table>,
    sources: Vec<Source>,
    span_actions: HashMap<PanelId, Vec<Option<Function>>>,
    /// When the latest turn of each conversation on screen first appeared.
    visible_runs: HashMap<RunId, std::time::Instant>,
    panes: Vec<Pane>,
    footers: HashMap<PanelId, naive_ui::StyledText>,
    rows_dirty: bool,
    reader_dirty: Option<PanelId>,
    data_dirty: bool,
    observed: Vec<(PanelId, u64, u64, usize)>,
    /// The focused window that the visible separators were drawn for.
    split_focus: Option<PanelId>,
    /// Labels by slot, and the sessions they were computed for.
    projects: Vec<String>,
    labeled: (usize, usize, u64),
}

enum TextSource {
    Content(TextSpec),
    Turn(PanelId, Function, bool),
}

struct Source {
    text: Option<TextSource>,
    dim_with: Option<PanelKey>,
    id: PanelId,
    bounds: Bounds,
    document: Option<Mount>,
    actions: Option<InputActions>,
    input: Option<InputView>,
}

impl Scene {
    pub fn invalidate(&mut self, app: &App, msg: &Msg) {
        match msg {
            Msg::Command(Command::Float(..)) => {}
            Msg::Command(Command::Normal) if app.mode() == naive_client::Mode::Terminal => {}
            Msg::Command(Command::EnterTerminal(id)) if *id == app.panel() => {}
            Msg::Command(Command::Insert | Command::Normal)
                if app.panel() == app.panels.prompt()
                    && app.field_focused()
                    && app.current().is_some() =>
            {
                if app.current().is_some_and(|s| !s.draft.is_empty())
                    || self.panes.iter().any(|p| {
                        p.id == app.panel()
                            && p.input
                                .as_ref()
                                .is_some_and(|input| !input.conceal.is_empty())
                    })
                {
                    self.size = None;
                }
            }
            Msg::Command(Command::Read {
                window,
                session,
                anchor,
            }) if app.view_anchor(*window, *session).is_some() == anchor.is_some() => {}
            Msg::Command(Command::FocusPanel(id))
                if app.panels.window(app.panels.owner(*id)).is_some()
                    || app.panels.window(app.panels.owner(app.panel())).is_some() =>
            {
                self.size = None
            }
            Msg::Agent(AgentEvent::Turn {
                change: Change::Item(_) | Change::Delta { .. } | Change::Final { .. },
                ..
            }) => {
                self.data_dirty |= self.sources.iter().any(|s| {
                    s.document
                        .as_ref()
                        .is_some_and(|d| d.node.contains_key("prepare").unwrap_or(false))
                })
            }
            Msg::Command(
                Command::ScrollPanel { .. } | Command::SetField(..) | Command::Prefetch(_),
            )
            | Msg::Terminal(_)
            | Msg::Wake
            | Msg::StorageFailed => {}
            Msg::Command(Command::ReaderAction(panel, ..)) => {
                self.reader_dirty =
                    (!self.rows_dirty || self.reader_dirty == Some(*panel)).then_some(*panel);
                self.rows_dirty = true;
            }
            Msg::Command(Command::ListKey(panel, keys, ..))
                if matches!(
                    keys.as_str(),
                    "j" | "k"
                        | "<Up>"
                        | "<Down>"
                        | "<C-u>"
                        | "<C-d>"
                        | "<C-b>"
                        | "<C-f>"
                        | "gg"
                        | "G"
                ) =>
            {
                self.reader_dirty =
                    (!self.rows_dirty || self.reader_dirty == Some(*panel)).then_some(*panel);
                self.rows_dirty = true;
            }
            Msg::Command(Command::ScrollList(..) | Command::FocusPanel(_)) => {
                self.reader_dirty = None;
                self.rows_dirty = true;
            }
            _ => self.size = None,
        }
    }

    pub fn refresh(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.size = None;
    }

    pub fn modal_input(&self, id: PanelId) -> bool {
        self.sources
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.input.as_ref())
            .is_some_and(|input| input.vim)
    }

    pub fn input_handler(&self, id: PanelId, action: InputAction) -> Option<Function> {
        let handlers = self.sources.iter().find(|s| s.id == id)?.actions.as_ref()?;
        match action {
            InputAction::Submit => Some(handlers.submit.clone()),
            other => handlers.controls.get(&other).cloned(),
        }
    }

    pub fn document(&self, panel: PanelId) -> Option<&Mount> {
        self.sources
            .iter()
            .find(|s| s.id == panel)?
            .document
            .as_ref()
    }

    pub fn document_key(
        &self,
        app: &App,
        panel: PanelId,
        keys: &str,
    ) -> Option<(Function, Option<Table>)> {
        let source = self.sources.iter().find(|s| s.id == panel)?;
        let cursor = app.panels.get(panel)?.list.as_ref()?.cursor.as_ref();
        source.document.as_ref()?.action(cursor?, Some(keys))
    }

    pub fn action(
        &self,
        panel: PanelId,
        key: Option<&ItemId>,
    ) -> Option<(Function, Option<Table>)> {
        if let Some(actions) = self.span_actions.get(&panel) {
            let ItemId::Integer(index) = key? else {
                return None;
            };
            return Some((actions.get(*index as usize)?.clone()?, None));
        }
        let source = self.sources.iter().find(|s| s.id == panel)?;
        if let Some(input) = &source.actions {
            let ItemId::Integer(index) = key? else {
                return None;
            };
            return Some((input.footer.get(*index as usize)?.clone()?, None));
        }
        source.document.as_ref()?.action(key?, None)
    }

    fn rebuild(
        &mut self,
        lua: &Lua,
        lent: &Table,
        app: &mut App,
        width: u16,
        height: u16,
        cell: Option<(u16, u16)>,
    ) -> Result<Table> {
        app.remember_capture();
        self.split_focus = None;
        app.clear_layout_splits();
        let sessions = (
            app.sessions().len(),
            app.live_sessions().count(),
            app.workspace().project_revision(),
        );
        if self.labeled != sessions {
            self.labeled = sessions;
            let labels = app.project_labels();
            self.projects = app
                .sessions()
                .iter()
                .map(|s| {
                    labels
                        .get(&(s.host.as_deref(), s.project()))
                        .map(ToString::to_string)
                        .unwrap_or_default()
                })
                .collect();
        }
        let ctx = context(lua, app, &self.projects, width, height)?;
        self.requests = ctx
            .get::<Option<Table>>("session")?
            .map(|session| session.get("requests"))
            .transpose()?;
        let ui: Table = lua.globals().get::<Table>("naive")?.get("ui")?;
        let terminal_context = TerminalContext {
            lua,
            previous: lua.set_app_data(Terminals::new(app)),
        };
        let root = ui.get::<Function>("compose")?.call::<Table>(&ctx)?;
        let mut seen = HashSet::new();
        let tree = parse_node(app, root, &mut seen, 0)?;
        let mut layout: Vec<_> = layout_nodes(app, tree, width, height, self.cursor)?
            .into_iter()
            .map(|(node, bounds)| (node, bounds, LayoutSlot::default()))
            .collect();
        layout.reverse();
        let mut surfaces: HashMap<_, _> = app
            .panels
            .iter()
            .filter(|(id, p)| {
                *id != app.panels.native_transcript()
                    && p.key.is_none()
                    && p.view.is_none()
                    && (*id != app.panels.native_prompt() || app.current().is_some())
            })
            .map(|(id, _)| (id.get(), id))
            .collect();
        let mut sources = Vec::new();
        let mut drafts = HashSet::new();
        let mut terminals = HashSet::new();
        let mut separators = Vec::new();
        let mut focused_area = None;
        let focused = app.panels.owner(app.panel());
        let check_bounds = |bounds: Bounds| {
            if bounds.width == 0
                || bounds.height == 0
                || bounds.x.saturating_add(bounds.width) > width
                || bounds.y.saturating_add(bounds.height) > height
            {
                return Err(Error::runtime("Workspace pane does not fit the viewport"));
            }
            Ok(())
        };
        let mut ready = Vec::with_capacity(layout.len());
        let scopes = lua.create_table()?;
        while let Some((leaf, bounds, slot)) = layout.pop() {
            check_bounds(bounds)?;
            match leaf {
                Leaf::Responsive(render, depth) => {
                    let child = lent.get::<Function>("track")?.call::<Table>((
                        false,
                        render,
                        bounds.width,
                        bounds.height,
                    ))?;
                    let tree = parse_node(app, child, &mut seen, depth + 1)?;
                    for (node, rect) in layout_in(app, tree, bounds, self.cursor)?.into_iter().rev()
                    {
                        layout.push((node, rect, slot));
                    }
                }
                Leaf::Overlay(children) => {
                    let [base, front] = *children;
                    layout.push((Leaf::Raised(Box::new(front)), bounds, slot));
                    for (child, rect) in
                        layout_in(app, base, bounds, self.cursor)?.into_iter().rev()
                    {
                        layout.push((child, rect, slot));
                    }
                }
                Leaf::Raised(front) => {
                    let area = bounds.overlay();
                    let slot = app.layout_overlay(slot, area, bounds);
                    for (child, rect) in
                        layout_in(app, *front, area, self.cursor)?.into_iter().rev()
                    {
                        layout.push((child, rect, slot));
                    }
                }
                Leaf::Split {
                    key,
                    horizontal,
                    initial,
                    ratio,
                    minimum,
                    children,
                } => {
                    let length = if horizontal {
                        bounds.width
                    } else {
                        bounds.height
                    };
                    let available = length.saturating_sub(1);
                    let size = match (ratio, initial) {
                        (true, Extent::Fraction(value)) => SplitSize::Percent(100.0 * value),
                        (true, Extent::Cells(n)) => {
                            SplitSize::Percent(100.0 * f64::from(n) / f64::from(available.max(1)))
                        }
                        (false, size) => SplitSize::Cells(size.resolve(available)),
                    };
                    let key = format!("@divider:{key}");
                    if !seen.insert(PanelKey::global(key.clone())) {
                        return Err(Error::runtime("Repeated divider key"));
                    }
                    let (id, [first, divider, second]) = app
                        .layout_split(key, bounds, horizontal, size, slot, minimum)
                        .map_err(Error::runtime)?;
                    separators.push((id, divider, slot));
                    for (node, area) in (*children).into_iter().zip([first, second]).rev() {
                        let child_slot = slot.child(id, area == second);
                        for (child, rect) in
                            layout_in(app, node, area, self.cursor)?.into_iter().rev()
                        {
                            layout.push((child, rect, child_slot));
                        }
                    }
                }
                Leaf::Windows {
                    resource,
                    key,
                    title,
                    follow,
                    reveal,
                    render,
                    projection,
                    scope,
                } => {
                    lent.get::<Function>("check_window")?
                        .call::<()>(&resource)?;
                    let root = resource.borrow::<Resource>()?.id;
                    if reveal {
                        app.reveal_resource(&key, root).map_err(Error::runtime)?;
                    }
                    let id = app
                        .mount_group(root, key.clone(), title, follow, bounds, slot)
                        .map_err(Error::runtime)?;
                    if id == focused {
                        focused_area = Some((bounds, slot.layer()));
                    }
                    let win = window_snapshot(lua, app, id, app.panels.window(id).unwrap())?;
                    win.set("group", key.as_str())?;
                    win.set("projection", projection.as_ref())?;
                    win.set("focused", focused == id)?;
                    win.set("width", bounds.width)?;
                    win.set("height", bounds.height)?;
                    let peers = lent
                        .get::<Function>("prepare_window")?
                        .call::<Table>((&win, &ctx, &scopes, scope))?;
                    ready.push((
                        Leaf::Prepared {
                            id,
                            render,
                            win,
                            peers,
                        },
                        bounds,
                        None,
                        slot,
                    ));
                }
                other => ready.push((other, bounds, None, slot)),
            }
        }
        drop(terminal_context);
        ready.reverse();
        while let Some((leaf, bounds, owner, slot)) = ready.pop() {
            if owner.is_some() {
                check_bounds(bounds)?;
            }
            let mut document = None;
            let mut styled = None;
            let mut dims = None;
            let mut input = None;
            let (id, actions) = match leaf {
                Leaf::Prepared {
                    id,
                    render,
                    win,
                    peers,
                } => {
                    let node = lent
                        .get::<Function>("render_window")?
                        .call((render, win, peers))?;
                    let actual = app.panels.window(id).unwrap().resource;
                    if let ResourceId::Terminal(key) = actual
                        && !terminals.insert(key)
                    {
                        return Err(Error::runtime("A terminal can only be visible once"));
                    }
                    let children = layout_window(app, node, &mut seen, id, bounds, self.cursor)?;
                    ready.extend(
                        children
                            .into_iter()
                            .rev()
                            .map(|(leaf, rect)| (leaf, rect, Some(id), slot)),
                    );
                    continue;
                }
                Leaf::Mounted(id) => {
                    app.layout_panel(id, slot);
                    app.panels.window_document(id, None);
                    sources.push(Source {
                        text: None,
                        dim_with: None,
                        id,
                        bounds,
                        document: None,
                        actions: None,
                        input: None,
                    });
                    continue;
                }
                Leaf::Surface(handle) => {
                    let id = surfaces
                        .remove(&handle)
                        .ok_or_else(|| Error::runtime("Unknown or repeated workspace surface"))?;
                    if id == app.panels.native_prompt() && (bounds.height < 3 || bounds.width < 5) {
                        return Err(Error::runtime(
                            "The prompt needs at least five columns and three rows",
                        ));
                    }
                    (id, None)
                }
                Leaf::Document(key, title, node) => {
                    let panel_key =
                        owner.map_or_else(|| PanelKey::global(&key), |w| PanelKey::window(w, &key));
                    let qualified = panel_key.to_string();
                    let id = if let Some(id) = owner
                        && node.get::<Option<u64>>("_window")? == Some(id.get())
                    {
                        app.panels.window_document(id, Some(panel_key));
                        id
                    } else {
                        app.panels.document_panel(panel_key, title)
                    };
                    document = Some(Mount {
                        node,
                        key: qualified,
                        owner,
                        cell,
                        frame: lua.create_table()?,
                        reading: None,
                    });
                    (id, None)
                }
                Leaf::Text {
                    key,
                    title,
                    text,
                    scroll,
                    context,
                    dim_with,
                } => {
                    let plain = match (&text, context.as_deref()) {
                        (Value::String(s), None) => Some(s.to_str()?),
                        (Value::Function(render), Some("turn" | "turn_footer")) if !scroll => {
                            let window = owner
                                .filter(|id| app.window_session(*id).is_some())
                                .ok_or_else(|| {
                                    Error::runtime("Turn text needs a conversation window")
                                })?;
                            styled = Some(TextSource::Turn(
                                window,
                                render.clone(),
                                context.as_deref() == Some("turn_footer"),
                            ));
                            None
                        }
                        (_, Some(_)) => {
                            return Err(Error::runtime(
                                "Expected a text renderer with context 'turn'",
                            ));
                        }
                        (Value::Table(_) | Value::Function(_), None) if !scroll => {
                            styled = Some(TextSource::Content(TextSpec::new(text)));
                            None
                        }
                        _ => {
                            return Err(Error::runtime(
                                "Expected text or styled lines. Scrolling requires a string.",
                            ));
                        }
                    };
                    dims = dim_with;
                    let panel_key = match owner {
                        Some(w) => PanelKey::window(w, key),
                        None => PanelKey::global(key),
                    };
                    (
                        app.panels.text(panel_key, title, plain.as_deref(), scroll),
                        None,
                    )
                }
                Leaf::Input(mut spec) => {
                    spec.layout(bounds)?;
                    let id = if let Some(session) = spec.draft {
                        if !drafts.insert(session)
                            || (app.current().is_some_and(|s| s.id == session)
                                && surfaces.remove(&app.panels.native_prompt().get()).is_none())
                        {
                            return Err(Error::runtime("Only one draft view can be mounted"));
                        }
                        app.panels
                            .draft(PanelKey::global(spec.key), spec.title, session)
                    } else {
                        let panel_key = match owner {
                            Some(w) => PanelKey::window(w, spec.key),
                            None => PanelKey::global(spec.key),
                        };
                        app.panels.input(panel_key, spec.title, spec.initial)
                    };
                    input = Some(spec.view);
                    (id, Some(spec.actions))
                }
                _ => return Err(Error::runtime("Unresolved workspace layout")),
            };
            app.layout_panel(id, slot);
            if let Some(window) = owner.filter(|w| *w != id) {
                app.panels.attach(id, window);
            }
            sources.push(Source {
                text: styled,
                dim_with: dims,
                id,
                bounds,
                document,
                actions,
                input,
            });
        }
        if !separators.is_empty() || !app.layout_overlays().is_empty() {
            self.split_focus = Some(focused);
        }
        if !separators.is_empty() {
            for source in &sources {
                if source.id == focused {
                    focused_area.get_or_insert_with(|| {
                        (
                            source.bounds,
                            app.layout_overlays()
                                .iter()
                                .position(|layer| layer.panels.contains(&source.id)),
                        )
                    });
                }
            }
            separators.sort_by_key(|(_, _, slot)| slot.layer());
            for group in separators.chunk_by(|a, b| a.2.layer() == b.2.layer()) {
                let areas: Vec<_> = group.iter().map(|(_, area, _)| *area).collect();
                let focus = focused_area
                    .filter(|(_, layer)| *layer == group[0].2.layer())
                    .map(|(area, _)| area);
                let lines = separator_lines(lua, &ui, &areas, focus.as_ref())?;
                for (i, &(id, bounds, slot)) in group.iter().enumerate() {
                    app.layout_panel(id, slot);
                    sources.push(Source {
                        id,
                        text: Some(TextSource::Content(TextSpec::new(Value::Table(
                            lines.raw_get(i + 1)?,
                        )))),
                        dim_with: None,
                        bounds,
                        document: None,
                        actions: None,
                        input: None,
                    });
                }
            }
        }
        if !sources.iter().any(|s| app.panels.focusable(s.id)) {
            return Err(Error::runtime("ui.root needs at least one focusable view"));
        }
        let visible: HashSet<_> = sources.iter().map(|s| s.id).collect();
        app.panels
            .retain_views(app.current().map(|s| s.id), |id| visible.contains(&id));
        if let Some(key) = ctx.get::<Option<String>>("restore_group")? {
            app.focus_group(key);
        }
        self.sources = sources;
        Ok(ctx)
    }

    fn retire(&mut self) {
        self.sources.clear();
        self.panes.clear();
        self.span_actions.clear();
        self.requests = None;
    }

    pub(super) fn visible_panels(&self) -> impl Iterator<Item = PanelId> + '_ {
        self.panes
            .iter()
            .filter(|pane| pane.bounds.width > 0 && pane.bounds.height > 0)
            .map(|pane| pane.id)
    }

    fn sync_resources(
        &self,
        lua: &Lua,
        lent: &Table,
        app: &App,
        session: Option<Table>,
    ) -> Result<()> {
        let live = lua.create_table()?;
        for (id, panel) in app.panels.iter() {
            if let Some(view) = &panel.view {
                live.raw_set(id.get(), Resource::get(lua, app, view.resource)?)?;
            }
        }
        let frames = lua.create_table()?;
        for source in &self.sources {
            if let Some(frame) = source.document.as_ref().map(|doc| &doc.frame) {
                frames.raw_push(frame)?;
            }
        }
        let drawn = lua.create_table()?;
        for id in self.visible_panels() {
            drawn.raw_set(app.panels.owner(id).get(), true)?;
            let bound = match app.panels.get(id).and_then(|p| p.input.as_ref()) {
                Some(naive_client::InputBuffer::Draft(s)) => Some(ResourceId::Draft(*s)),
                _ if id == app.panels.native_prompt() => {
                    app.current().map(|s| ResourceId::Draft(s.id))
                }
                _ if id == app.panels.native_transcript() => {
                    app.current().map(|s| ResourceId::Conversation(s.id))
                }
                _ => None,
            };
            if let Some(resource) = bound {
                live.raw_set(id.get(), Resource::get(lua, app, resource)?)?;
                drawn.raw_set(id.get(), true)?;
            }
        }
        lua.scope(|scope| {
            let retained = scope.create_function(|_, handle: AnyUserData| {
                Ok(handle.borrow::<Resource>()?.retained(app))
            })?;
            lent.get::<Function>("finish_windows")?.call::<()>((
                live,
                retained,
                session,
                drawn,
                frames,
                !self.sources.is_empty(),
            ))
        })?;
        Ok(())
    }

    fn prepare(&mut self, lua: &Lua, lent: &Table, app: &App) -> Result<()> {
        self.footers.clear();
        let vim = self.modal_input(app.panel());
        for i in 0..self.sources.len() {
            let source = &self.sources[i];
            let Some(TextSource::Turn(window, render, true)) = &source.text else {
                continue;
            };
            let Some(j) = self.sources.iter().position(|s| {
                s.id == *window
                    && s.document.is_some()
                    && s.bounds.x == source.bounds.x
                    && s.bounds.width == source.bounds.width
                    && s.bounds.y + s.bounds.height == source.bounds.y
            }) else {
                continue;
            };
            let height = self.sources[j].bounds.height + source.bounds.height;
            let mut actions = vec![];
            let text = transcript::TurnView {
                lua,
                lent,
                app,
                window: *window,
                vim,
                visible_runs: &mut self.visible_runs,
            }
            .draw(
                render,
                source.bounds.width,
                height.saturating_sub(1),
                &mut actions,
            )
            .unwrap_or_else(turn_error);
            let used = text.lines.len().min(usize::from(height - 1)) as u16;
            self.span_actions.insert(source.id, actions);
            self.footers.insert(source.id, text);
            if used != source.bounds.height {
                self.reader_dirty = None;
                self.rows_dirty = true;
            }
            self.sources[j].bounds.height = height - used;
            self.sources[i].bounds.y = self.sources[j].bounds.y + height - used;
            self.sources[i].bounds.height = used;
        }

        let requested = if let Some(panel) = self.reader_dirty {
            let Some(doc) = self.document(panel) else {
                return Ok(());
            };
            let Some(callback) = doc.node.get::<Option<Function>>("prepare")? else {
                return Ok(());
            };
            Some(callback)
        } else {
            None
        };
        let mut jobs = Vec::<(Function, Vec<u16>, Vec<Table>)>::new();
        for source in &self.sources {
            if let Some(doc) = &source.document
                && let Some(f) = doc.node.get::<Option<Function>>("prepare")?
                && requested.as_ref().is_none_or(|job| job == &f)
            {
                let width = doc.inner(source.bounds)?.0.width;
                let view = lua.create_table()?;
                view.set("key", doc.key.as_str())?;
                view.set("height", source.bounds.height)?;
                if let Some((_, widths, views)) = jobs.iter_mut().find(|(job, _, _)| job == &f) {
                    widths.push(width);
                    views.push(view);
                } else {
                    jobs.push((f, vec![width], vec![view]));
                }
            }
        }
        if jobs.is_empty() {
            return Ok(());
        }
        lend(lua, lent, app, || {
            let render = lua.create_function(|lua, (f, args): (Function, mlua::MultiValue)| {
                rendering(lua, || f.call::<mlua::MultiValue>(args))
            })?;
            for (job, widths, views) in jobs {
                job.call::<()>((widths, &render, views))?;
            }
            lent.get::<Function>("finish_buffers")?.call::<()>(())
        })
    }

    fn render(&mut self, lua: &Lua, app: &mut App) -> Result<()> {
        app.reconcile_focus(self.sources.iter().map(|s| s.id));
        if (self.reader_dirty.is_some() || self.data_dirty && !self.rows_dirty)
            && self.panes.len() == self.sources.len()
        {
            let group = self
                .reader_dirty
                .and_then(|id| self.document(id))
                .map(|d| d.node.get::<Option<Function>>("prepare"))
                .transpose()?
                .flatten();
            for (source, pane) in self.sources.iter_mut().zip(&mut self.panes) {
                let Some(doc) = &mut source.document else {
                    continue;
                };
                if self.reader_dirty.is_none_or(|id| id == source.id)
                    || group.is_some() && doc.node.get::<Option<Function>>("prepare")? == group
                {
                    pane.document = Some(doc.render(lua, app, source.id, source.bounds)?);
                }
            }
            return Ok(());
        }
        self.panes.clear();
        for source in &mut self.sources {
            let id = source.id;
            let bounds = source.bounds;
            let document = source
                .document
                .as_mut()
                .map(|d| d.render(lua, app, id, bounds))
                .transpose()?;
            self.panes.push(Pane {
                text: None,
                id,
                bounds,
                document,
                input: source.input.clone(),
            });
        }
        Ok(())
    }
}

fn key_context(runtime: &Runtime, app: &App, preview: naive_ui::KeyPreview) -> Result<Table> {
    let naive_ui::KeyPreview {
        prefix,
        global,
        text_mode,
    } = preview;
    let lua = &runtime.lua;
    let matches = lua.create_table()?;
    if let Some(mode) = text_mode {
        runtime.modal.text_hints(
            app.focused_list().and_then(|l| l.document),
            mode,
            prefix,
            &matches,
        )?;
    } else {
        for (keys, desc) in app.keymap.continuations(prefix, global) {
            let entry = lua.create_table()?;
            entry.set("keys", keys)?;
            entry.set("desc", desc)?;
            matches.raw_push(entry)?;
        }
    }
    let ctx = lua.create_table()?;
    ctx.set("prefix", prefix)?;
    ctx.set("global", global)?;
    ctx.set("visual", app.visual_selection())?;
    ctx.set("list", app.focused_list().is_some())?;
    ctx.set("matches", matches)?;
    Ok(ctx)
}

impl Workspace for Runtime {
    fn cover(&mut self, app: &mut App) {
        let frame = app.terminal_revision();
        if self.scene.covered == Some(frame) {
            return;
        }
        app.clear_layout_splits();
        self.scene.covered = Some(frame);
        self.scene.refresh();
        self.scene.retire();
        if let Err(error) = self.scene.sync_resources(&self.lua, &self.lent, app, None) {
            app.notify(format!("Lua · {error}"));
        }
    }

    fn theme(&self) -> std::rc::Rc<naive_ui::Theme> {
        self.theme.borrow().clone()
    }

    fn set_focus(&mut self, app: &mut App, focus: Option<bool>) {
        if self.scene.focus == focus {
            return;
        }
        self.scene.focus = focus;
        let emit = || -> Result<()> {
            let event = self.lua.create_table()?;
            event.set("attached", focus.is_some())?;
            event.set("focused", focus == Some(true))?;
            self.lent
                .get::<Function>("route")?
                .call(("workspace.focus", event))
        };
        if let Err(error) = emit() {
            app.notify(format!("Lua · {error}"));
        }
    }

    fn set_cell(&mut self, cell: Option<(u16, u16)>) {
        if self.cell != cell {
            self.cell = cell;
            self.scene.refresh();
        }
    }

    fn resolve_graphics(
        &mut self,
        app: &mut App,
        visible: &mut std::collections::BTreeMap<String, Option<std::sync::Arc<naive_ui::Graphic>>>,
    ) {
        if visible.is_empty() && !self.had_pending_graphics {
            return;
        }
        self.had_pending_graphics = !visible.is_empty();
        let result = rendering(&self.lua, || {
            let pending = self.lua.create_table_with_capacity(0, visible.len())?;
            for (key, slot) in visible {
                if let Some(data) = naive_backend::graphic(key) {
                    *slot = Some(std::sync::Arc::new(png(key.clone(), data)));
                }
                pending.raw_set(key.as_str(), slot.is_none())?;
            }
            self.lent
                .get::<Function>("image_visibility")?
                .call::<()>(pending)
        });
        if let Err(error) = result {
            app.notify(format!("Lua · {error}"));
        }
    }

    fn float(&mut self, app: &mut App, width: u16, height: u16) -> Option<FloatView> {
        let spec = self.float.as_mut()?;
        rendering(&self.lua, || {
            spec.compose(&self.lua, &self.lent, app, width, height, self.cell)
        })
        .unwrap_or_else(|error| {
            app.close_float();
            app.notify(format!("Lua · {error}"));
            None
        })
    }

    fn passive_floats(
        &mut self,
        app: &mut App,
        width: u16,
        height: u16,
        prefix: Option<naive_ui::KeyPreview>,
    ) -> (Vec<FloatView>, Option<std::time::Duration>) {
        self.passive_targets.clear();
        if self
            .lent
            .raw_get::<Option<Table>>("passive")
            .ok()
            .flatten()
            .is_some_and(|table| table.raw_len() == 0)
        {
            return (Vec::new(), None);
        }
        let mut views = Vec::new();
        let mut targets = Vec::new();
        let mut delay: Option<u32> = None;
        let mut failure = None;
        let result = lend(&self.lua, &self.lent, app, || {
            FrameState::sync(&self.lua, app, None);
            let ctx = self.lua.create_table()?;
            ctx.set("width", width)?;
            ctx.set("height", height)?;
            ctx.set("elapsed_ms", self.started.elapsed().as_millis() as u64)?;
            ctx.set("dialog", app.float().is_some())?;
            if let Some(preview) = prefix {
                let keys = key_context(self, app, preview)?;
                keys.set("width", width)?;
                keys.set("height", height)?;
                ctx.set("keys", keys)?;
            }
            let renderers: Vec<Function> = self.lent.get("passive")?;
            for render in renderers {
                match rendering(&self.lua, || {
                    crate::float::passive(render, &ctx, width, height)
                }) {
                    Ok((view, ms)) => {
                        if let Some((view, view_targets)) = view {
                            views.push(view);
                            targets.push(view_targets);
                        }
                        if let Some(ms) = ms {
                            delay = Some(delay.map_or(ms, |old| old.min(ms)));
                        }
                    }
                    Err(error) => failure = Some(error),
                }
            }
            Ok(())
        });
        self.passive_targets = targets;
        if let Some(error) = result.err().or(failure) {
            app.notify(format!("Lua · {error}"));
        }
        (
            views,
            delay.map(|ms| std::time::Duration::from_millis(ms.max(1).into())),
        )
    }

    fn compose_with_titles(
        &mut self,
        app: &mut App,
        width: u16,
        height: u16,
        cursor: DraftCursor,
        mode: naive_ui::EffectiveMode,
        title: &mut dyn FnMut(ResourceId) -> Option<String>,
    ) -> &[Pane] {
        self.bind_hooks(app);
        FrameState::sync(&self.lua, app, Some(mode));
        FrameState::sync_cursor(&self.lua, cursor);
        let size = Some((width, height));
        let scene = &mut self.scene;
        scene.covered = None;
        scene.span_actions.clear();
        if scene.cursor != cursor {
            if (mode == naive_ui::EffectiveMode::Insert
                && app.current().is_some_and(|s| !s.draft.is_empty()))
                || scene
                    .panes
                    .iter()
                    .filter_map(|p| p.input.as_ref())
                    .any(|input| {
                        input
                            .conceal
                            .iter()
                            .any(|span| scene.cursor.reveals(span) != cursor.reveals(span))
                    })
            {
                scene.size = None;
            }
            scene.cursor = cursor;
        }
        let elapsed = app.current().and_then(|s| match &s.setup {
            Some(Setup::Running { since, .. }) => Some(since.elapsed().as_secs()),
            _ => None,
        });
        if scene.setup_seconds != elapsed {
            scene.setup_seconds = elapsed;
            scene.size = None;
        }
        if scene.terminal_revision != app.terminal_revision() {
            scene.terminal_revision = app.terminal_revision();
            scene.size = None;
        }
        for &(id, revision, history, turns) in &scene.observed {
            if let Some(session) = app.window_session(id) {
                if session.turns.len() != turns {
                    scene.size = None;
                }
                scene.data_dirty |=
                    session.revision != revision || session.history_revision != history;
            }
        }
        if scene.size != size
            || ((scene.data_dirty || scene.rows_dirty) && !scene.sources.is_empty())
        {
            let before = app.current().map(|s| s.id);
            let lua = &self.lua;
            let result = (|| -> Result<()> {
                if scene.size != size
                    || scene.data_dirty
                    || scene.panes.len() != scene.sources.len()
                {
                    scene.reader_dirty = None;
                }
                scene.data_dirty &= scene.size == size;
                let mut layout = (scene.size != size)
                    .then(|| {
                        rendering(lua, || {
                            scene.rebuild(lua, &self.lent, app, width, height, self.cell)
                        })
                    })
                    .transpose()?;
                scene.prepare(lua, &self.lent, app)?;
                rendering(lua, || scene.render(lua, app))?;
                let focused = app.panels.owner(app.panel());
                let mut staged = None;
                for doc in scene.sources.iter().filter_map(|s| s.document.as_ref()) {
                    if doc.frame.get::<bool>("reflow")? {
                        let views = match &staged {
                            Some(views) => views,
                            None => staged.insert(lua.create_table()?),
                        };
                        views.set(doc.key.as_str(), &doc.frame)?;
                    }
                }
                if staged.is_some()
                    || before != app.current().map(|s| s.id)
                    || scene.split_focus.is_some_and(|seen| seen != focused)
                {
                    scene.reader_dirty = None;
                    self.lent.set("staged_readers", staged)?;
                    let next = (|| -> Result<Table> {
                        let ctx = rendering(lua, || {
                            scene.rebuild(lua, &self.lent, app, width, height, self.cell)
                        })?;
                        scene.prepare(lua, &self.lent, app)?;
                        rendering(lua, || scene.render(lua, app))?;
                        Ok(ctx)
                    })();
                    self.lent.set("staged_readers", Value::Nil)?;
                    layout = Some(next?);
                }
                if layout.is_some() || scene.sources.iter().any(|s| s.document.is_some()) {
                    if let Some(ctx) = layout {
                        scene.sync_resources(lua, &self.lent, app, ctx.get("session")?)?
                    } else {
                        for source in &scene.sources {
                            if let Some(doc) = &source.document {
                                doc.frame.get::<Function>("publish")?.call::<()>(())?
                            }
                        }
                    }
                    for source in &mut scene.sources {
                        if let Some((session, anchor)) =
                            source.document.as_mut().and_then(|d| d.reading.take())
                        {
                            app.read_window(source.id, session, anchor);
                        }
                    }
                }
                Ok(())
            })();
            scene.reader_dirty = None;
            scene.rows_dirty = false;
            scene.observed = scene
                .sources
                .iter()
                .filter(|s| s.document.is_some())
                .filter_map(|s| {
                    app.window_session(s.id).map(|session| {
                        (
                            s.id,
                            session.revision,
                            session.history_revision,
                            session.turns.len(),
                        )
                    })
                })
                .collect();
            scene.data_dirty = false;
            scene.size = size;
            if let Err(error) = result {
                app.notify(format!("Lua · {error}"));
                app.panels.retain_views(None, |_| false);
                app.clear_layout_splits();
                scene.retire();
                let pane = |id, y, height| Pane {
                    text: None,
                    id,
                    bounds: Bounds {
                        x: 0,
                        y,
                        width,
                        height,
                    },
                    document: None,
                    input: None,
                };
                let status = height.saturating_sub(1);
                let prompt = if app.current().is_some() {
                    status.saturating_sub(3)
                } else {
                    status
                };
                scene.panes = vec![pane(app.panels.native_transcript(), 0, prompt)];
                if prompt < status {
                    scene
                        .panes
                        .push(pane(app.panels.native_prompt(), prompt, status - prompt));
                }
                let status_id = app.panels.text(
                    PanelKey::global("@emergency:status"),
                    "Status".into(),
                    None,
                    false,
                );
                scene.panes.push(pane(status_id, status, height - status));
                let restore = app.focused_group().map(str::to_owned);
                app.reconcile_focus(scene.panes.iter().map(|p| p.id));
                if let Some(key) = restore {
                    app.focus_group(key);
                }
                if let Err(cleanup) = scene.sync_resources(lua, &self.lent, app, None) {
                    app.notify(format!("Lua · {error} (cleanup: {cleanup})"));
                }
            }
            FrameState::sync(&self.lua, app, None);
        }
        if scene.sources.is_empty()
            && let Some(status_pane) = scene.panes.last_mut().filter(|pane| {
                app.panels
                    .get(pane.id)
                    .is_some_and(|panel| panel.local_key() == Some("@emergency:status"))
            })
        {
            status_pane.text = Some(emergency_status_text(app));
        }
        let vim = scene.modal_input(app.panel());
        for (source, pane) in scene.sources.iter().zip(&mut scene.panes) {
            if let Some(text) = scene.footers.remove(&source.id) {
                pane.text = Some(text);
            } else if let Some(spec) = &source.text {
                let mut actions = Vec::new();
                let result = rendering(&self.lua, || match spec {
                    TextSource::Content(spec) => {
                        spec.draw(&self.lua, &self.lent, source.bounds, title, &mut actions)
                    }
                    TextSource::Turn(window, render, auto) => transcript::TurnView {
                        lua: &self.lua,
                        lent: &self.lent,
                        app,
                        window: *window,
                        vim,
                        visible_runs: &mut scene.visible_runs,
                    }
                    .draw(
                        render,
                        source.bounds.width,
                        if *auto {
                            scene
                                .sources
                                .iter()
                                .find(|s| s.id == *window && s.document.is_some())
                                .map_or(source.bounds.height, |doc| {
                                    (doc.bounds.height + source.bounds.height).saturating_sub(1)
                                })
                        } else {
                            source.bounds.height
                        },
                        &mut actions,
                    ),
                });
                if result.is_ok() {
                    scene.span_actions.insert(source.id, actions);
                }
                pane.text = Some(result.unwrap_or_else(|error| {
                    if matches!(spec, TextSource::Turn(..)) {
                        return turn_error(error);
                    }
                    app.notify(format!("Lua · {error}"));
                    FrameState::sync(&self.lua, app, None);
                    Default::default()
                }));
            }
            if let Some(text) = &mut pane.text {
                text.dim_with.clone_from(&source.dim_with);
            }
        }
        let shown: HashSet<RunId> = scene
            .visible_panels()
            .filter_map(|id| Some(app.window_session(id)?.latest()?.id))
            .collect();
        scene.visible_runs.retain(|run, _| shown.contains(run));
        FrameState::sync_panes(&self.lua, app, &scene.panes);
        &scene.panes
    }
}

pub(super) fn terminal_list(lua: &Lua, live: &[LiveTerminal]) -> Result<Table> {
    let items = lua.create_table()?;
    for terminal in live {
        items.raw_push(terminal_item(lua, terminal)?)?;
    }
    Ok(items)
}

pub(super) fn terminal_item(lua: &Lua, terminal: &LiveTerminal) -> Result<Table> {
    let item = lua.create_table()?;
    item.set("host", terminal.spec.host.as_deref())?;
    item.set("cwd", terminal.spec.cwd.as_path())?;
    item.set("command", terminal.spec.argv.clone())?;
    item.set("resource", Resource::terminal(lua, terminal.resource)?)?;
    if let ResourceId::Terminal(id) = terminal.resource {
        item.set("id", id)?;
    }
    item.set("process", terminal.process())?;
    Ok(item)
}

/// The options that apply to a session, each with its current value.
pub(super) fn option_list<'a>(
    lua: &Lua,
    options: impl IntoIterator<Item = (&'a OptionSpec, &'a str)>,
) -> Result<Table> {
    let items = lua.create_table()?;
    for (spec, value) in options {
        let item = lua.create_table_with_capacity(0, 5)?;
        item.set("id", spec.id.as_str())?;
        item.set("name", spec.name.as_str())?;
        item.set("value", value)?;
        let choices = lua.create_table_with_capacity(spec.choices.len(), 0)?;
        for choice in &spec.choices {
            let entry = lua.create_table_with_capacity(0, 3)?;
            entry.set("id", choice.id.as_str())?;
            entry.set("label", choice.label.as_str())?;
            entry.set("detail", choice.detail.as_str())?;
            if choice.id == value {
                item.set("label", choice.label.as_str())?;
            }
            choices.raw_push(entry)?;
        }
        item.set("choices", choices)?;
        items.raw_push(item)?;
    }
    Ok(items)
}

/// Wrapped lines share one set of cell bounds and image sources. A plugin
/// can extend the row after its last line even when captions differ in height.
pub(super) fn html_lines(lua: &Lua, rows: Vec<naive_ui::TextRow>, width: usize) -> Result<Table> {
    let lines = styled_rows(lua, &rows, width)?;
    let mut offset = 0;
    let bounds = |row: &naive_ui::TextRow| {
        let cells = row.cells.as_ref();
        cells.map(|cells| (cells.row, cells.columns.clone()))
    };
    for group in rows.chunk_by(|a, b| bounds(a) == bounds(b)) {
        let first = offset;
        offset += group.len();
        let Some(bounds) = &group[0].cells else {
            continue;
        };
        if bounds.columns.is_empty() || group.iter().all(|r| r.actions.is_empty()) {
            continue;
        }
        let cells = lua.create_table()?;
        for range in bounds.columns.iter() {
            let cell = lua.create_table()?;
            cell.set("column", range.start)?;
            cell.set("width", range.len())?;
            let mut sources = Vec::new();
            for image in group.iter().flat_map(|r| &r.actions) {
                if range.contains(&image.range.start)
                    && sources.last() != Some(&image.value.as_ref())
                {
                    sources.push(image.value.as_ref());
                }
            }
            cell.set("images", sources)?;
            cells.raw_push(cell)?;
        }
        for index in first..offset {
            lines
                .raw_get::<Table>(index + 1)?
                .set("cells", cells.clone())?;
        }
    }
    Ok(lines)
}

/// Rows that fit the width, for Lua to place in a dialog.
pub(super) fn styled_rows<R: std::borrow::Borrow<naive_ui::TextRow>>(
    lua: &Lua,
    rows: impl AsRef<[R]>,
    width: usize,
) -> Result<Table> {
    project_rows(lua, rows, Some(width))
}

pub(super) fn project_rows<R: std::borrow::Borrow<naive_ui::TextRow>>(
    lua: &Lua,
    rows: impl AsRef<[R]>,
    grid: Option<usize>,
) -> Result<Table> {
    let rows = rows.as_ref();
    let lines = lua.create_table_with_capacity(rows.len(), 0)?;
    let mut last_block: Option<(*const naive_ui::CodeBlock, Table)> = None;
    let mut block_id = 0usize;
    for row in rows {
        let row = row.borrow();
        let line = lua.create_table()?;
        let mut skip = 0;
        if grid.is_none() {
            if row.rule {
                line.raw_set("rule", true)?;
            }
            if let Some((prefix, rest)) = row.logical_prefix() {
                skip = prefix.len();
                if row.decorative_prefix() {
                    line.raw_set("prefix", prefix)?;
                }
                line.raw_set("continuation", rest)?;
            }
        }
        let prefix = (skip > 0 && row.decorative_prefix())
            .then(|| lua.create_table())
            .transpose()?;
        let mut column = row.inset;
        for (text, style) in row.spans() {
            let push = |parts: &Table,
                        text: &str,
                        display: Option<&str>,
                        action: Option<&naive_ui::TextAction>|
             -> Result<()> {
                let span = lua.create_table_with_capacity(0, 2)?;
                span.raw_set("text", text)?;
                if let Some(display) = display {
                    span.raw_set("display", display)?;
                }
                if !style.tone.is_empty() {
                    span.raw_set("style", style.tone)?;
                }
                if style.bold {
                    span.raw_set("bold", true)?;
                }
                if style.italic {
                    span.raw_set("italic", true)?;
                }
                if let Some(action) = action {
                    span.raw_set("action", &*action.value)?;
                    span.raw_set("underline", action.underline)?;
                }
                parts.raw_push(span)
            };
            let cut = skip.min(text.len());
            skip -= cut;
            if cut > 0 {
                if let Some(prefix) = &prefix {
                    push(prefix, &text[..cut], None, None)?;
                } else {
                    for (source, display) in row.markers(&text[..cut]) {
                        push(&line, source, display, None)?;
                    }
                }
            }
            let text = &text[cut..];
            if text.is_empty() {
                continue;
            }
            if grid.is_some() || row.actions.is_empty() {
                push(&line, text, None, None)?;
                continue;
            }
            let mut start = 0;
            let mut active = None;
            for (i, glyph) in text.grapheme_indices(true) {
                let index = row.actions.partition_point(|a| a.range.end <= column);
                let action = row.actions.get(index).filter(|a| a.range.contains(&column));
                if active != action {
                    if i > start {
                        push(&line, &text[start..i], None, active)?;
                    }
                    start = i;
                    active = action;
                }
                column += if glyph == "\t" { 4 } else { glyph.width() };
            }
            push(&line, &text[start..], None, active)?;
        }
        if let Some(prefix) = prefix {
            line.raw_set("prefix_spans", prefix)?;
        }
        if let Some(level) = row.heading {
            line.raw_set("heading", level)?;
        }
        if let Some(background) = row.background {
            line.raw_set("background", background)?;
        }
        if let Some(block) = &row.code_block {
            let ptr = std::sync::Arc::as_ptr(block);
            let entry = match &last_block {
                Some((prev, table)) if *prev == ptr => table.clone(),
                _ => {
                    block_id += 1;
                    let table = lua.create_table_with_capacity(0, 3)?;
                    table.raw_set("id", block_id)?;
                    table.raw_set("language", &*block.language)?;
                    table.raw_set("text", &*block.text)?;
                    last_block = Some((ptr, table.clone()));
                    table
                }
            };
            line.raw_set("code_block", entry)?;
        }
        if let (Some(width), Some(_)) = (grid, row.background) {
            let space = width.saturating_sub(row.text.width());
            let span = lua.create_table_with_capacity(0, 1)?;
            span.raw_set("text", " ".repeat(space))?;
            line.raw_push(span)?;
        }
        lines.raw_push(line)?;
    }
    Ok(lines)
}

pub(crate) fn parse_thumbnail(source: &Table) -> Result<naive_ui::Thumbnail> {
    let rgba: mlua::LuaString = source.get("rgba")?;
    let mut image = naive_ui::Thumbnail::new(
        &rgba.as_bytes(),
        source.get("columns")?,
        source.get("rows")?,
    )
    .ok_or_else(|| Error::runtime("Invalid image body"))?;
    if let (Ok(w @ 1..), Ok(h @ 1..)) = (source.get("width"), source.get("height")) {
        image.size = (w, h);
    }
    image.graphic = thumbnail_graphic(source)?.map(std::sync::Arc::new);
    if image.graphic.is_none()
        && let Value::String(key) = source.get("graphic")?
    {
        image.graphic = Some(std::sync::Arc::new(naive_ui::Graphic {
            key: key.to_string_lossy(),
            pixels: naive_ui::Pixels::Pending,
            ..Default::default()
        }));
    }
    Ok(image)
}

pub(crate) fn thumbnail_graphic(source: &Table) -> Result<Option<naive_ui::Graphic>> {
    let graphic = match source.get("graphic")? {
        Value::String(key) => {
            let key = key.to_string_lossy();
            naive_backend::graphic(&key).map(|data| (key, data))
        }
        Value::UserData(data) => data.borrow::<naive_backend::OriginalImage>()?.get(),
        _ => None,
    };
    Ok(graphic.map(|(key, data)| png(key, data)))
}

fn png(key: String, data: naive_backend::Graphic) -> naive_ui::Graphic {
    naive_ui::Graphic {
        key,
        width: data.width,
        height: data.height,
        pixels: naive_ui::Pixels::Png,
        data: data.png,
    }
}

struct LazyJson {
    backing: Table,
    meta: Table,
}

struct LazyObject {
    data: std::sync::Arc<serde_json::Value>,
    cache: Option<Table>,
}

fn materialize_lazy(lua: &Lua, table: &Table, backing: &Table) -> Result<()> {
    let Some(data) = backing.raw_get::<Option<mlua::AnyUserData>>(table)? else {
        return Ok(());
    };
    let (value, cache) = {
        let mut object = data.borrow_mut::<LazyObject>()?;
        (std::sync::Arc::clone(&object.data), object.cache.take())
    };
    backing.raw_set(table, Value::Nil)?;
    table.set_metatable(None)?;
    if let serde_json::Value::Object(map) = &*value {
        for (k, v) in map {
            let cached = match &cache {
                Some(cache) => cache.raw_get::<Value>(k.as_str())?,
                None => Value::Nil,
            };
            let entry = if cached.is_nil() {
                lua.to_value(v)?
            } else {
                cached
            };
            table.raw_set(k.as_str(), entry)?;
        }
    }
    Ok(())
}

fn lazy_json_tables(lua: &Lua) -> Result<(Table, Table)> {
    if let Some(state) = lua.app_data_ref::<LazyJson>() {
        return Ok((state.backing.clone(), state.meta.clone()));
    }
    let backing = lua.create_table()?;
    let weak = lua.create_table_with_capacity(0, 1)?;
    weak.raw_set("__mode", "k")?;
    backing.set_metatable(Some(weak))?;

    let meta = lua.create_table_with_capacity(0, 4)?;
    let backing_idx = backing.clone();
    meta.raw_set(
        "__index",
        lua.create_function(move |lua, (table, key): (Table, Value)| {
            let Value::String(key_str) = key else {
                return Ok(Value::Nil);
            };
            let Ok(key_utf8) = key_str.to_str() else {
                return Ok(Value::Nil);
            };
            let Some(data) = backing_idx.raw_get::<Option<mlua::AnyUserData>>(&table)? else {
                return Ok(Value::Nil);
            };
            let mut object = data.borrow_mut::<LazyObject>()?;
            if let Some(cache) = &object.cache {
                let hit = cache.raw_get::<Value>(&key_str)?;
                if !hit.is_nil() {
                    return Ok(hit);
                }
            }
            let Some(entry) = object.data.as_object().and_then(|map| map.get(&*key_utf8)) else {
                return Ok(Value::Nil);
            };
            let mutable = matches!(
                entry,
                serde_json::Value::Object(_) | serde_json::Value::Array(_)
            );
            let converted = lua.to_value(entry)?;
            if mutable {
                let cache = match &object.cache {
                    Some(cache) => cache,
                    None => object.cache.insert(lua.create_table()?),
                };
                cache.raw_set(key_str, converted.clone())?;
            }
            Ok(converted)
        })?,
    )?;
    let backing_new = backing.clone();
    meta.raw_set(
        "__newindex",
        lua.create_function(move |lua, (table, key, value): (Table, Value, Value)| {
            materialize_lazy(lua, &table, &backing_new)?;
            table.raw_set(key, value)
        })?,
    )?;
    let backing_pairs = backing.clone();
    let next_fn: Function = lua.globals().get("next")?;
    meta.raw_set(
        "__pairs",
        lua.create_function(move |lua, table: Table| {
            materialize_lazy(lua, &table, &backing_pairs)?;
            Ok((next_fn.clone(), table, Value::Nil))
        })?,
    )?;
    let backing_mat = backing.clone();
    meta.raw_set(
        "__materialize",
        lua.create_function(move |lua, table: Table| materialize_lazy(lua, &table, &backing_mat))?,
    )?;
    lua.set_app_data(LazyJson {
        backing: backing.clone(),
        meta: meta.clone(),
    });
    Ok((backing, meta))
}

fn shared_value_to_lua(lua: &Lua, value: &naive_client::SharedValue) -> Result<Value> {
    let Some(arc) = value.share() else {
        return Ok(Value::Nil);
    };
    match &*arc {
        serde_json::Value::Object(map) if !map.is_empty() => {
            let (backing, meta) = lazy_json_tables(lua)?;
            let table = lua.create_table()?;
            let object = lua.create_any_userdata(LazyObject {
                data: arc,
                cache: None,
            })?;
            backing.raw_set(&table, object)?;
            table.set_metatable(Some(meta))?;
            Ok(Value::Table(table))
        }
        serde_json::Value::Object(_) => Ok(Value::Table(lua.create_table()?)),
        other => lua.to_value(other),
    }
}

fn transcript_item(lua: &Lua, item: &Item) -> Result<Table> {
    let spec = lua.create_table_with_capacity(0, 6)?;
    spec.raw_set("id", item.id.as_str())?;
    spec.raw_set("kind", item.info.kind.as_str())?;
    spec.raw_set("title", item.info.title.as_str())?;
    spec.raw_set("foldable", item.is_foldable())?;
    let data = shared_value_to_lua(lua, &item.info.data)?;
    if !data.is_nil() {
        spec.raw_set("data", data)?;
    }
    spec.raw_set("status", item_status(item.info.status))?;
    Ok(spec)
}

fn item_status(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Running => "running",
        ItemStatus::Completed => "completed",
        ItemStatus::Failed => "failed",
        ItemStatus::Declined => "declined",
        ItemStatus::Interrupted => "interrupted",
    }
}

/// Let Lua read any session during a call. Nothing is copied until it asks.
pub(super) fn lend<R>(
    lua: &Lua,
    lent: &Table,
    app: &App,
    call: impl FnOnce() -> Result<R>,
) -> Result<R> {
    let session = |id: usize| {
        let session = id.checked_sub(1).and_then(|i| app.sessions().get(i));
        session.ok_or_else(|| Error::runtime("Unknown session"))
    };
    lua.scope(|scope| {
        let sessions = scope.create_function(
            |lua,
             (writable, prefix, id, active, uuid): (
                bool,
                Option<String>,
                Option<usize>,
                bool,
                Option<String>,
            )| {
                let uuid = match uuid.map(|s| s.parse::<naive_client::Uuid>()).transpose() {
                    Ok(uuid) => uuid,
                    Err(_) => return Ok(Vec::new()),
                };
                let id = if active {
                    let Some(current) = app.current() else {
                        return Ok(Vec::new());
                    };
                    let active_id = current.id.index() + 1;
                    if id.is_some_and(|id| id != active_id) {
                        return Ok(Vec::new());
                    }
                    Some(active_id)
                } else {
                    id
                };
                let mut options = OptionSnapshots::default();
                let mut labels = None;
                let slots = match id {
                    None => app.sessions(),
                    Some(0) => &[],
                    Some(id) => app.sessions().get(id - 1..id).unwrap_or_default(),
                };
                slots
                    .iter()
                    .filter(|s| !s.deleted && uuid.is_none_or(|value| s.uuid == value))
                    .filter(|s| {
                        prefix
                            .as_ref()
                            .is_none_or(|p| s.links.keys().any(|k| k.starts_with(p)))
                    })
                    .filter(|s| !writable || !app.read_only(s.id))
                    .map(|s| {
                        if id.is_some() || uuid.is_some() {
                            return session_item(lua, app, s, &app.label(s));
                        }
                        let labels = labels.get_or_insert_with(|| app.project_labels());
                        options.item(lua, app, s, &labels[&(s.host.as_deref(), s.project())])
                    })
                    .collect::<Result<Vec<_>>>()
            },
        )?;
        lent.set("sessions", sessions)?;
        lent.set(
            "terminal_id",
            scope.create_function(|_, resource: mlua::AnyUserData| {
                let id = resource.borrow::<Resource>()?.id;
                Ok(match id {
                    ResourceId::Terminal(n) if app.terminals().iter().any(|t| t.resource == id) => {
                        Some(n)
                    }
                    _ => None,
                })
            })?,
        )?;
        lent.set(
            "terminal_text",
            scope.create_function(
                |lua, (resource, limit): (mlua::AnyUserData, Option<usize>)| {
                    let id = resource.borrow::<Resource>()?.id;
                    let Some(text) = app
                        .terminals()
                        .iter()
                        .find(|t| t.resource == id)
                        .and_then(LiveTerminal::text)
                    else {
                        return Ok(None);
                    };
                    let text = text.trim_end();
                    let tail = match limit {
                        Some(0) => "",
                        Some(n) => text
                            .rmatch_indices('\n')
                            .nth(n - 1)
                            .map_or(text, |(i, _)| &text[i + 1..]),
                        None => text,
                    };
                    lua.create_string(tail).map(Some)
                },
            )?,
        )?;
        lent.set(
            "options",
            scope.create_function(
                |lua,
                 (backend, overrides, id, host): (
                    Option<String>,
                    Option<naive_client::Settings>,
                    Option<usize>,
                    Option<String>,
                )| {
                    let (name, id) = match backend.as_deref() {
                        Some(name) => (name, id.map(session).transpose()?.map(|s| s.id)),
                        None => {
                            let Some(current) = app.current() else {
                                return lua.create_table();
                            };
                            (app.backend(current.id), Some(current.id))
                        }
                    };
                    let overrides = overrides.unwrap_or_default();
                    let choices = match (id, host) {
                        (None, Some(host)) => app.preview_options_on(&host, name, &overrides),
                        _ => app.preview_options(name, id, &overrides),
                    };
                    option_list(
                        lua,
                        choices
                            .into_iter()
                            .map(|(spec, choice)| (spec, choice.id.as_str())),
                    )
                },
            )?,
        )?;
        lent.set(
            "layout_split",
            scope.create_function(|lua, ()| {
                Ok(lua
                    .app_data_ref::<naive_client::Panels>()
                    .is_some_and(|p| app.has_layout_split(p.focused())))
            })?,
        )?;
        lent.set(
            "windows",
            scope.create_function(|lua, current_only: bool| {
                let items = lua.create_table()?;
                let Some(panels) = lua.app_data_ref::<naive_client::Panels>() else {
                    return Ok(items);
                };
                let focused = panels.owner(panels.focused());
                for leaf in app.window_leaves() {
                    let id = leaf.id;
                    if current_only && id != focused {
                        continue;
                    }
                    let Some(view) = panels.window(id) else {
                        continue;
                    };
                    let snapshot = window_snapshot(lua, app, id, view)?;
                    snapshot.set("anchor_turn", view.anchor.map(|a| a.turn + 1))?;
                    snapshot.set(
                        "anchor_item",
                        view.anchor.filter(|a| !a.is_display()).map(|a| a.item),
                    )?;
                    snapshot.set("group", leaf.group)?;
                    snapshot.set("independent", leaf.independent)?;
                    snapshot.set("visible", leaf.visible)?;
                    snapshot.set("focused", focused == id)?;
                    items.raw_push(snapshot)?;
                }
                Ok(items)
            })?,
        )?;
        lent.set(
            "split_size",
            scope.create_function(|_, key: String| {
                Ok(match app.split_size(&format!("@divider:{key}")) {
                    Some(SplitSize::Percent(n)) => (Some(n / 100.0), Some("ratio")),
                    Some(SplitSize::Cells(n)) => (Some(f64::from(n)), Some("cells")),
                    None => (None, None),
                })
            })?,
        )?;
        lent.set(
            "window_resource",
            scope.create_function(|lua, key: String| {
                app.window_root(&key)
                    .map(|id| Resource::get(lua, app, id))
                    .transpose()
            })?,
        )?;
        lent.set(
            "draft",
            scope.create_function(|lua, id: usize| lua.create_string(&session(id)?.draft))?,
        )?;
        lent.set(
            "conversation",
            app.current()
                .map(|s| Resource::get(lua, app, ResourceId::Conversation(s.id)))
                .transpose()?,
        )?;
        lent.set("session", app.current().map_or(0, |s| s.id.index() + 1))?;
        lent.set(
            "interruptible",
            scope.create_function(|_, id: usize| {
                Ok(app.interruptible(session(id)?.id).map(|run| run.index))
            })?,
        )?;
        lent.set(
            "turns",
            scope.create_function(
                |lua,
                 (id, last, items, output, through, offsets): (
                    usize,
                    usize,
                    usize,
                    bool,
                    usize,
                    Option<Table>,
                )| {
                    turns(
                        lua,
                        session(id)?,
                        last,
                        items,
                        output,
                        through,
                        offsets.as_ref(),
                    )
                },
            )?,
        )?;
        lent.set(
            "revision",
            scope.create_function(|_, id: usize| {
                let s = session(id)?;
                Ok((s.revision, s.history_revision))
            })?,
        )?;
        let result = call();
        lent.set("sessions", Value::Nil)?;
        lent.set("terminal_id", Value::Nil)?;
        lent.set("terminal_text", Value::Nil)?;
        lent.set("options", Value::Nil)?;
        lent.set("draft", Value::Nil)?;
        lent.set("conversation", Value::Nil)?;
        lent.set("session", Value::Nil)?;
        lent.set("window_resource", Value::Nil)?;
        lent.set("split_size", Value::Nil)?;
        lent.set("windows", Value::Nil)?;
        lent.set("layout_split", Value::Nil)?;
        lent.set("interruptible", Value::Nil)?;
        lent.set("turns", Value::Nil)?;
        lent.set("revision", Value::Nil)?;
        result
    })
}

/// The latest turns with their latest items, or the reason why there are none yet.
fn turns(
    lua: &Lua,
    session: &Session,
    last: usize,
    items: usize,
    output: bool,
    through: usize,
    offsets: Option<&Table>,
) -> Result<(Option<Table>, Option<String>)> {
    if session.turns.is_empty() {
        match &session.history {
            History::Ready => {}
            History::Unloaded => return Ok((None, None)),
            History::Loading => return Ok((None, Some("loading".into()))),
            History::Failed(reason) => return Ok((None, Some(reason.clone()))),
        }
    }
    let list = lua.create_table()?;
    let end = through.min(session.turns.len());
    let latest = &session.turns[end.saturating_sub(last)..end];
    let total: usize = latest.iter().map(|turn| turn.items.len()).sum();
    let mut skip = total.saturating_sub(items);
    for (index, turn) in latest.iter().enumerate() {
        let spec = lua.create_table()?;
        spec.set("index", end - latest.len() + index + 1)?;
        let run = if turn.key != 0 {
            turn.key
        } else {
            (turn.id.index + 1) as u64
        };
        spec.set("run", run)?;
        spec.set("structure", turn.structure_revision)?;
        spec.set("active", turn.active())?;
        let previous = offsets
            .map(|t| t.raw_get::<Option<Table>>(run))
            .transpose()?
            .flatten();
        let same_structure = previous.as_ref().is_some_and(|p| {
            p.raw_get::<Option<u64>>(1).ok().flatten() == Some(turn.structure_revision)
        });
        let cache = previous
            .as_ref()
            .map(|p| p.raw_get::<Option<Table>>(2))
            .transpose()?
            .flatten();
        let revision = turn
            .items
            .iter()
            .fold(0u64, |sum, item| sum.wrapping_add(item.revision));
        if same_structure
            && let Some(p) = &cache
            && p.raw_get::<Option<mlua::LuaString>>("prompt")?
                .is_some_and(|s| *s.as_bytes() == *turn.prompt.as_bytes())
            && p.raw_get::<Option<usize>>("count")? == Some(turn.items.len())
            && p.raw_get::<Option<bool>>("active")? == Some(turn.active())
            && p.raw_get::<Option<u64>>("revision")? == Some(revision)
        {
            list.raw_push(run)?;
            continue;
        }
        spec.set("uuid", turn.uuid.to_string())?;
        spec.set("revision", revision)?;
        spec.set("notice", turn.notice.as_deref())?;
        spec.set("prompt", turn.prompt.as_str())?;
        spec.set("prompt_item", transcript::prompt(lua, turn)?)?;
        spec.set("accepted", turn.prompt_status == ItemStatus::Completed)?;
        transcript::status(&spec, turn)?;
        let items = lua.create_table()?;
        let skipped = skip.min(turn.items.len());
        skip -= skipped;
        for (n, item) in turn.items[skipped..].iter().enumerate() {
            let entry = transcript_item(lua, item)?;
            if output || !item.info.is_tool() {
                let pos = skipped + n;
                let from = previous
                    .as_ref()
                    .filter(|_| {
                        same_structure
                            || cache.as_ref().is_some_and(|p| {
                                p.raw_get::<Option<u64>>(2 * pos + 1).ok().flatten()
                                    == Some(item.revision)
                                    && p.raw_get::<String>(2 * pos + 2)
                                        .is_ok_and(|id| id == item.id)
                            })
                    })
                    .map(|p| p.raw_get::<Option<usize>>(item.id.as_str()))
                    .transpose()?
                    .flatten()
                    .unwrap_or_default();
                entry.set("offset", from)?;
                entry.set(
                    "text",
                    item.text
                        .get(from..)
                        .ok_or_else(|| Error::runtime("invalid item offset"))?,
                )?;
                entry.set("revision", item.revision)?;
            }
            items.raw_push(entry)?;
        }
        spec.set("items", items)?;
        if turn.active() {
            let index = end - latest.len() + index + 1;
            spec.set("requests", request_list(lua, turn, index)?)?;
        }
        list.raw_push(spec)?;
    }
    Ok((Some(list), None))
}

/// Scoped to one list, so catalog changes and new defaults take effect
/// on the next read without invalidating snapshots held by callbacks.
#[derive(Default)]
struct OptionSnapshots<'a>(HashMap<(Option<&'a str>, &'a str, &'a naive_client::Settings), Table>);

impl<'a> OptionSnapshots<'a> {
    fn item(&mut self, lua: &Lua, app: &'a App, s: &'a Session, project: &str) -> Result<Table> {
        let item = session_fields(lua, app, s, project)?;
        let meta = match self
            .0
            .entry((s.host.as_deref(), app.backend(s.id), &s.options))
        {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let build: Function = lua.named_registry_value("naive.option_snapshot")?;
                entry.insert(build.call(session_options(lua, app, s)?)?)
            }
        };
        item.set_metatable(Some(meta.clone()))?;
        Ok(item)
    }
}

fn session_options(lua: &Lua, app: &App, s: &Session) -> Result<Table> {
    let options = app.options(s.id);
    option_list(lua, options.iter().map(|(o, c)| (*o, c.id.as_str())))
}

/// Outlives a frame in Lua, so it only has plain values and stable handles.
pub(super) fn session_item(lua: &Lua, app: &App, s: &Session, project: &str) -> Result<Table> {
    let item = session_fields(lua, app, s, project)?;
    item.set("options", session_options(lua, app, s)?)?;
    Ok(item)
}

fn session_fields(lua: &Lua, app: &App, s: &Session, project: &str) -> Result<Table> {
    let active = app.current().is_some_and(|current| current.id == s.id);
    let item = lua.create_table_with_capacity(0, 32)?;
    item.raw_set("id", s.id.index() + 1)?;
    item.raw_set("host", s.host.as_deref())?;
    item.raw_set("uuid", s.uuid.to_string())?;
    if let Some(parent) = s.parent {
        item.raw_set("parent", parent.index() + 1)?;
    }
    if let Some(conv) = &s.conversation {
        item.raw_set("native_id", conv.native_id.as_str())?;
        item.raw_set("conversation_provider", conv.provider.as_str())?;
    }
    if !s.previous_conversations.is_empty() {
        let previous = lua.create_table_with_capacity(s.previous_conversations.len(), 0)?;
        for segment in &s.previous_conversations {
            let entry = lua.create_table_with_capacity(0, 2)?;
            entry.raw_set("provider", segment.conversation.provider.as_str())?;
            entry.raw_set("native_id", segment.conversation.native_id.as_str())?;
            previous.raw_push(entry)?;
        }
        item.raw_set("previous_conversations", previous)?;
    }
    item.raw_set("active", active)?;
    item.raw_set("visited", app.visited(s.id))?;
    item.raw_set("updated_at", s.updated_at)?;
    item.raw_set(
        "conversation",
        Resource::get(lua, app, ResourceId::Conversation(s.id))?,
    )?;
    item.raw_set(
        "draft_resource",
        Resource::get(lua, app, ResourceId::Draft(s.id))?,
    )?;
    let requests = match s.active_turn() {
        Some(turn) => request_list(lua, turn, s.turns.len())?,
        None => lua.create_table()?,
    };
    item.raw_set("requests", requests)?;
    if let Some(title) = s.title.as_deref() {
        item.raw_set("title", title)?;
    }
    item.raw_set("project", project)?;
    item.raw_set("root", s.project())?;
    item.raw_set("cwd", s.directory.as_path())?;
    let backend = app.backend(s.id);
    item.raw_set("provider", backend)?;
    item.raw_set("send_failed", s.send_failed)?;
    item.raw_set("loaded_turns", s.turns.len())?;
    item.raw_set("has_older", s.has_older())?;
    item.raw_set("older_failed", s.older_failed)?;
    item.raw_set("unseen_turns", s.unseen_turns())?;
    item.raw_set("ready", s.setup.is_none())?;
    item.raw_set("queued", s.queued())?;
    if let Some(setup) = &s.setup {
        let info = lua.create_table_with_capacity(0, 3)?;
        match setup {
            Setup::Deferred => info.raw_set("state", "deferred")?,
            Setup::Running { since, step } => {
                let seconds = since.elapsed().as_secs();
                info.raw_set("state", "running")?;
                info.raw_set("seconds", seconds)?;
                item.raw_set("setup_seconds", seconds)?;
                if let Some(step) = step.as_deref() {
                    info.raw_set("step", step)?;
                    item.raw_set("setup_step", step)?;
                }
            }
            Setup::Failed(reason) => {
                info.raw_set("state", "failed")?;
                info.raw_set("error", reason.as_str())?;
            }
        }
        item.raw_set("setup", info)?;
    }
    item.raw_set(
        "history",
        match &s.history {
            History::Unloaded => "unloaded",
            History::Loading => "loading",
            History::Ready => "ready",
            History::Failed(_) => "failed",
        },
    )?;
    if let Some(advertised) = s.advertised {
        item.raw_set(
            "advertised",
            match advertised {
                AdvertisedTurn::Queued => "queued",
                AdvertisedTurn::Sending => "sending",
                AdvertisedTurn::Running => "running",
                AdvertisedTurn::NeedsInput => "needs_input",
            },
        )?;
    }
    if let Some(result) = s.summary.result {
        item.raw_set(
            "last_result",
            match result {
                LastResult::Completed => "completed",
                LastResult::Interrupted => "interrupted",
                LastResult::Failed => "failed",
            },
        )?;
    }
    item.raw_set("active_turn", s.active_turn().is_some())?;
    if let Some(turn) = s.latest() {
        let latest = lua.create_table_with_capacity(0, 2)?;
        latest.raw_set(
            "status",
            match turn.status {
                Status::Queued => "queued",
                Status::Sending => "sending",
                Status::Running => "running",
                Status::Finished(Outcome::Completed) => "completed",
                Status::Finished(Outcome::Interrupted) => "interrupted",
                Status::Finished(Outcome::Failed(_)) => "failed",
            },
        )?;
        latest.raw_set("requests", !turn.requests.is_empty())?;
        item.raw_set("latest_turn", latest)?;
    }
    let status: String = lua
        .named_registry_value::<Function>("naive.session_status")?
        .call(&item)?;
    item.raw_set("status", status)?;
    item.raw_set("unread", s.summary.unread())?;
    item.raw_set(
        "finished",
        s.summary.result.is_some()
            && s.setup.is_none()
            && s.active_turn().is_none()
            && !matches!(s.history, History::Failed(_)),
    )?;
    item.raw_set("saved", s.conversation.is_some())?;
    if let Some(stage) = s.stage.as_deref() {
        item.raw_set("stage", stage)?;
    }
    let links = lua.create_table_with_capacity(0, s.links.len())?;
    for (k, v) in &s.links {
        links.raw_set(k.as_str(), v.as_str())?;
    }
    item.raw_set("links", links)?;
    item.raw_set("busy", s.busy())?;
    item.raw_set("steerable", app.steerable(s.id))?;
    item.raw_set("background", s.background())?;
    if let Some(context) = s.context
        && s.conversation
            .as_ref()
            .is_some_and(|r| r.provider == backend)
    {
        let window = lua.create_table_with_capacity(0, 2)?;
        window.raw_set("used", context.used)?;
        window.raw_set("limit", context.limit)?;
        item.raw_set("context", window)?;
    }
    item.raw_set("has_draft", !s.draft.is_empty())?;
    let text = s
        .latest()
        .filter(|turn| !matches!(turn.status, Status::Finished(_)))
        .map_or(&s.draft, |turn| &turn.prompt);
    if !text.is_empty() {
        let preview: String = text
            .graphemes(true)
            .take(80)
            .take_while(|g| !g.contains(['\r', '\n']))
            .collect();
        let trimmed = preview.trim();
        if !trimmed.is_empty() {
            item.raw_set("preview", trimmed)?;
        }
    }
    Ok(item)
}

fn context(lua: &Lua, app: &App, projects: &[String], width: u16, height: u16) -> Result<Table> {
    let ctx = lua.create_table()?;
    ctx.set("width", width)?;
    ctx.set("terminals", terminal_list(lua, app.terminals())?)?;
    let windows = lua.create_table()?;
    for (key, resource) in app.terminal_windows().chain(app.resource_tabs()) {
        windows.set(key, Resource::get(lua, app, resource)?)?;
    }
    ctx.set("windows", windows)?;
    let selected = lua.create_table()?;
    for (key, resource) in app.selected_resources() {
        selected.set(key, Resource::get(lua, app, resource)?)?;
    }
    ctx.set("selected", selected)?;
    ctx.set("focused_group", app.focused_group())?;
    if let Some(id) = app.last_conversation_window()
        && let Some(view) = app.panels.window(id)
    {
        ctx.set("last_conversation", id.get())?;
        ctx.set("conversation_window", window_snapshot(lua, app, id, view)?)?;
    }
    ctx.set("height", height)?;
    let active = app.current().map(|s| s.id);
    ctx.set("active", active.map(|id| id.index() + 1))?;
    let sessions = lua.create_table_with_capacity(projects.len(), 0)?;
    let mut options = OptionSnapshots::default();
    let slots = app.sessions().iter().zip(projects);
    for (s, project) in slots.filter(|(s, _)| !s.deleted) {
        let item = options.item(lua, app, s, project)?;
        if Some(s.id) == active {
            ctx.set("session", item.clone())?;
        }
        sessions.raw_push(item)?;
    }
    ctx.set("sessions", sessions)?;
    let surfaces = lua.create_table()?;
    if let Some(session) = active {
        ctx.set(
            "draft",
            Resource::get(lua, app, ResourceId::Draft(session))?,
        )?;
        ctx.set("draft_text", app.sessions()[session.index()].draft.as_str())?;
        ctx.set("following", app.anchor(session).is_none())?;
        surfaces.set("prompt", app.panels.native_prompt().get())?;
    }
    ctx.set("surfaces", surfaces)?;
    let panels = lua.create_table()?;
    for (id, p) in app
        .panels
        .iter()
        .filter(|(_, p)| p.key.is_none() && p.lines.is_some())
    {
        let node = lua.create_table()?;
        node.set("kind", "surface")?;
        node.set("id", id.get())?;
        node.set("title", p.title.as_str())?;
        panels.raw_push(node)?;
    }
    ctx.set("panels", panels)?;
    Ok(ctx)
}

enum Leaf {
    Responsive(Function, u8),
    Prepared {
        id: PanelId,
        render: Option<Function>,
        win: Table,
        peers: Table,
    },
    Overlay(Box<[Node<Leaf>; 2]>),
    Raised(Box<Node<Leaf>>),
    Split {
        key: String,
        horizontal: bool,
        initial: Extent,
        ratio: bool,
        minimum: [u16; 2],
        children: Box<[Node<Leaf>; 2]>,
    },
    Mounted(PanelId),
    Surface(u64),
    Windows {
        resource: AnyUserData,
        key: String,
        title: String,
        follow: Option<bool>,
        reveal: bool,
        scope: Option<Table>,
        render: Option<Function>,
        projection: Option<Value>,
    },
    Document(String, String, Table),
    Text {
        key: String,
        title: String,
        text: Value,
        scroll: bool,
        context: Option<String>,
        dim_with: Option<PanelKey>,
    },
    Input(Box<InputSpec>),
}

fn separator_lines(
    lua: &Lua,
    ui: &Table,
    areas: &[Bounds],
    focused: Option<&Bounds>,
) -> Result<Table> {
    let rect = |area: &Bounds| {
        let rect = lua.create_table_with_capacity(0, 4)?;
        rect.set("x", area.x)?;
        rect.set("y", area.y)?;
        rect.set("width", area.width)?;
        rect.set("height", area.height)?;
        Ok::<_, Error>(rect)
    };
    let rects = lua.create_table_with_capacity(areas.len(), 0)?;
    for area in areas {
        rects.raw_push(rect(area)?)?;
    }
    ui.get::<Function>("window_separators")?
        .call((rects, focused.map(rect).transpose()?))
}

fn layout_window(
    app: &App,
    node: Table,
    seen: &mut HashSet<PanelKey>,
    id: PanelId,
    area: Bounds,
    cursor: DraftCursor,
) -> Result<Vec<(Leaf, Bounds)>> {
    let native = !matches!(
        app.panels.window(id).unwrap().resource,
        ResourceId::Plugin(..)
    );
    let tree = parse_node(app, node, &mut HashSet::new(), 0)?;
    let mut children = layout_nodes(app, tree, area.width, area.height, cursor)?;
    let mut mounted = false;
    for (child, rect) in &mut children {
        let local = match child {
            Leaf::Surface(handle) if native && *handle == id.get() && !mounted => {
                *child = Leaf::Mounted(id);
                mounted = true;
                None
            }
            Leaf::Document(key, _, node) => {
                if node.get::<Option<u64>>("_window")? == Some(id.get())
                    && !mounted
                    && app.window_session(id).is_some()
                {
                    mounted = true;
                }
                Some(key.as_str())
            }
            Leaf::Text { key, .. } => Some(key.as_str()),
            Leaf::Input(input) if input.draft.is_none() => Some(input.key.as_str()),
            Leaf::Input(input) => {
                if !seen.insert(PanelKey::global(input.key.clone())) {
                    return Err(Error::runtime("Duplicate draft key"));
                }
                None
            }
            _ => {
                return Err(Error::runtime(
                    "A split cannot mount another window or surface",
                ));
            }
        };
        if let Some(key) = local
            && !seen.insert(PanelKey::window(id, key))
        {
            return Err(Error::runtime("Duplicate window widget key"));
        }
        rect.x += area.x;
        rect.y += area.y;
    }
    if native && !mounted {
        return Err(Error::runtime("A split layout must include win:view()"));
    }
    Ok(children)
}

fn layout_in(
    app: &App,
    tree: Node<Leaf>,
    area: Bounds,
    cursor: DraftCursor,
) -> Result<Vec<(Leaf, Bounds)>> {
    let mut children = layout_nodes(app, tree, area.width, area.height, cursor)?;
    for (_, rect) in &mut children {
        rect.x += area.x;
        rect.y += area.y;
    }
    Ok(children)
}

fn layout_nodes(
    app: &App,
    tree: Node<Leaf>,
    width: u16,
    height: u16,
    cursor: DraftCursor,
) -> Result<Vec<(Leaf, Bounds)>> {
    tree.layout_measured(width, height, |leaf, columns| {
        let Leaf::Input(spec) = leaf else { return None };
        if !spec.view.vim {
            return None;
        }
        let limit = spec.max_rows?.max(1);
        let inner = columns.saturating_sub(2 * spec.view.inset());
        let session = app.sessions().get(spec.draft?.index())?;
        let caret = if app.current().is_some_and(|s| s.id == session.id) {
            cursor
        } else {
            DraftCursor::Inactive
        };
        let (text, _) = caret.display(&session.draft, &spec.view.conceal);
        let visible = if session.draft.is_empty() {
            &spec.view.placeholder[..]
        } else {
            &text
        };
        let rows = naive_ui::draft_rows(visible, inner)
            .take(limit.into())
            .count();
        Some((rows as u16).saturating_add(spec.view.extra_rows()))
    })
    .map_err(Error::external)
}

pub(crate) fn extent(value: f64) -> Result<Extent> {
    if value > 0.0 && value < 1.0 {
        Ok(Extent::Fraction(value))
    } else if value.fract() == 0.0 && (0.0..=f64::from(u16::MAX)).contains(&value) {
        Ok(Extent::Cells(value as u16))
    } else {
        Err(Error::runtime(
            "Expected whole cells (0–65535) or a fraction between 0 and 1",
        ))
    }
}

pub(crate) fn node_extent(node: &Table, key: &str) -> Result<Option<Extent>> {
    node.get::<Option<f64>>(key)?.map(extent).transpose()
}

fn parse_node(
    app: &App,
    node: Table,
    seen: &mut HashSet<PanelKey>,
    depth: u8,
) -> Result<Node<Leaf>> {
    if depth > 32 {
        return Err(Error::runtime("Workspace layout exceeds 32 levels"));
    }
    let kind = node.get::<String>("kind")?;
    let view = match kind.as_str() {
        "row" | "column" => {
            let children = node
                .sequence_values::<Table>()
                .map(|value| parse_node(app, value?, seen, depth + 1))
                .collect::<Result<Vec<_>>>()?;
            if kind == "row" {
                View::Row(children)
            } else {
                View::Column(children)
            }
        }
        "responsive" => View::Leaf(Leaf::Responsive(node.get("render")?, depth)),
        "overlay" => {
            if node.raw_len() != 2 {
                return Err(Error::runtime("ui.overlay needs two children"));
            }
            View::Leaf(Leaf::Overlay(Box::new([
                parse_node(app, node.raw_get(1)?, seen, depth + 1)?,
                parse_node(app, node.raw_get(2)?, seen, depth + 1)?,
            ])))
        }
        "surface" => View::Leaf(Leaf::Surface(node.get("id")?)),
        "document" | "text" | "input" | "windows" | "split" => {
            let key = match node.get::<Option<String>>("key")? {
                Some(key) if !key.is_empty() => key,
                None if kind == "text" => format!("@text:{}", seen.len()),
                _ => return Err(Error::runtime("Expected a nonempty view key")),
            };
            if !seen.insert(PanelKey::global(key.clone())) {
                return Err(Error::runtime(format!("Duplicate view key: {key}")));
            }
            let title = node
                .get::<Option<String>>("title")?
                .unwrap_or_default()
                .replace(char::is_control, " ");
            View::Leaf(match kind.as_str() {
                "split" => {
                    if node.raw_len() != 2 {
                        return Err(Error::runtime("ui.split needs two children"));
                    }
                    let horizontal = match node.get::<Option<String>>("direction")?.as_deref() {
                        None | Some("right") => true,
                        Some("down") => false,
                        _ => return Err(Error::runtime("Expected right or down")),
                    };
                    let initial = node_extent(&node, "size")?.unwrap_or(Extent::Fraction(0.5));
                    let ratio = match node.get::<Option<String>>("sizing")?.as_deref() {
                        None => matches!(initial, Extent::Fraction(_)),
                        Some("ratio") => true,
                        Some("cells") => false,
                        _ => return Err(Error::runtime("Expected ratio or cells")),
                    };
                    Leaf::Split {
                        key,
                        horizontal,
                        initial,
                        ratio,
                        minimum: [
                            node.get::<Option<u16>>("min_first")?.unwrap_or(1),
                            node.get::<Option<u16>>("min_second")?.unwrap_or(1),
                        ],
                        children: Box::new([
                            parse_node(app, node.raw_get(1)?, seen, depth + 1)?,
                            parse_node(app, node.raw_get(2)?, seen, depth + 1)?,
                        ]),
                    }
                }
                "windows" => {
                    let resource = node.get::<AnyUserData>("resource")?;
                    let root = resource.borrow::<Resource>()?.id;
                    Leaf::Windows {
                        resource,
                        key,
                        title: if title.is_empty() {
                            if matches!(root, ResourceId::Terminal(_)) {
                                "Terminal".into()
                            } else {
                                "Transcript".into()
                            }
                        } else {
                            title
                        },
                        follow: node.get("follow")?,
                        reveal: node.get("reveal")?,
                        scope: node.get("scope")?,
                        render: node.get("render")?,
                        projection: match node.get::<Value>("projection")? {
                            Value::Nil => None,
                            value @ (Value::Function(_) | Value::Table(_)) => Some(value),
                            _ => {
                                return Err(Error::runtime(
                                    "Expected a transcript projection function or table",
                                ));
                            }
                        },
                    }
                }
                "document" => Leaf::Document(key, title, node.clone()),
                "input" => Leaf::Input(Box::new(InputSpec::parse(&node, key, title, app)?)),
                _ => Leaf::Text {
                    key,
                    title,
                    text: node.get("text")?,
                    scroll: node.get("scroll")?,
                    context: node.get("context")?,
                    dim_with: node
                        .get::<Option<String>>("dim_with")?
                        .map(|key| PanelKey::parse(&key)),
                },
            })
        }
        _ => return Err(Error::runtime(format!("Unknown workspace view: {kind}"))),
    };
    Ok(Node {
        width: node_extent(&node, "width")?,
        height: node_extent(&node, "height")?,
        view,
    })
}

fn emergency_status_text(app: &App) -> naive_ui::StyledText {
    naive_ui::StyledText {
        lines: vec![naive_ui::Line {
            graphics: vec![],
            spans: vec![Span {
                text: app
                    .notice()
                    .unwrap_or_default()
                    .replace(char::is_control, " "),
                style: "text".into(),
                ..Default::default()
            }],
            background: Some("panel".into()),
        }],
        clickable: vec![false],
        ..Default::default()
    }
}

fn turn_error(error: Error) -> naive_ui::StyledText {
    naive_ui::StyledText {
        lines: vec![naive_ui::Line {
            graphics: vec![],
            spans: vec![Span {
                text: format!("Lua · {error}").replace(char::is_control, " "),
                style: "warning".into(),
                ..Default::default()
            }],
            background: None,
        }],
        clickable: vec![false],
        ..Default::default()
    }
}
