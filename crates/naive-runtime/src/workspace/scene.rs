use super::{
    layout::{Leaf, layout_in, layout_nodes, layout_window, parse_node, separator_lines},
    snapshot::{context, window_snapshot},
};
use crate::document::Mount;
use crate::runtime::{Terminals, rendering};
use crate::workspace::input::InputActions;
use crate::workspace::text::TextSpec;
use crate::workspace::{Resource, lend, transcript};
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, Value};
use naive_client::{
    AgentEvent, App, Change, Command, InputAction, ItemId, LayoutSlot, Msg, PanelId, PanelKey,
    ResourceId, RunId, SplitSize,
};
use naive_ui::{Bounds, DraftCursor, Extent, InputView, Pane, Span};
use std::collections::{HashMap, HashSet};

mod compose;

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

#[derive(Default)]
pub(crate) struct Scene {
    /// Multiple callbacks can invalidate the layout before the host draws it.
    pub(crate) revision: u64,
    focus: Option<bool>,
    size: Option<(u16, u16)>,
    cursor: DraftCursor,
    terminal_revision: u64,
    covered: Option<u64>,
    setup_seconds: Option<u64>,
    pub(crate) requests: Option<Table>,
    sources: Vec<Source>,
    span_actions: HashMap<PanelId, Vec<Option<Function>>>,
    /// When the latest turn of each conversation on screen first appeared.
    visible_runs: HashMap<RunId, std::time::Instant>,
    panes: Vec<Pane>,
    footers: HashMap<PanelId, naive_ui::StyledText>,
    rows_dirty: bool,
    redraw_only: bool,
    reader_dirty: Option<PanelId>,
    document_redraws: HashMap<PanelId, std::time::Instant>,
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
                            && p.input().is_some_and(|input| !input.conceal.is_empty())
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
                if self.modal_input(*id)
                    || app.panels.window(app.panels.owner(*id)).is_some()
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
        self.document_redraws.clear();
        self.requests = None;
    }

    pub(crate) fn visible_panels(&self) -> impl Iterator<Item = PanelId> + '_ {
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
                    let view = doc.render(lua, app, source.id, source.bounds)?;
                    if let Some(delay) = view.redraw_after {
                        self.document_redraws
                            .insert(source.id, std::time::Instant::now() + delay);
                    } else {
                        self.document_redraws.remove(&source.id);
                    }
                    pane.content = naive_ui::PaneContent::Document(view);
                }
            }
            return Ok(());
        }
        self.panes.clear();
        self.document_redraws.clear();
        for source in &mut self.sources {
            let id = source.id;
            let bounds = source.bounds;
            let content = if let Some(doc) = &mut source.document {
                let view = doc.render(lua, app, id, bounds)?;
                if let Some(delay) = view.redraw_after {
                    self.document_redraws
                        .insert(id, std::time::Instant::now() + delay);
                }
                naive_ui::PaneContent::Document(view)
            } else if let Some(input) = &source.input {
                naive_ui::PaneContent::Input(input.clone())
            } else {
                naive_ui::PaneContent::Panel
            };
            self.panes.push(Pane {
                id,
                bounds,
                content,
            });
        }
        Ok(())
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
