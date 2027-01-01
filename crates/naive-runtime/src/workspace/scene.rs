use super::{
    layout::{Leaf, layout_in, layout_nodes, layout_window, parse_node, separator_lines},
    snapshot::{context, window_snapshot},
};
use crate::document::Mount;
use crate::runtime::{Terminals, rendering};
use crate::workspace::input::InputActions;
use crate::workspace::text::{Draw, TextSpec};
use crate::workspace::{Resource, lend};
use mlua::{AnyUserData, Error, Function, Lua, Result, Table, Value};
use naive_client::{
    AgentEvent, App, Change, Command, InputAction, ItemId, LayoutSlot, Msg, PanelId, PanelKey,
    ResourceId, SplitSize,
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
    panes: Vec<Pane>,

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

struct Source {
    text: Option<Box<TextSpec>>,
    decoration: Option<naive_ui::PaneContent>,
    frame: Option<(Bounds, u8)>,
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
            Msg::Command(Command::ReaderAction(panel, ..) | Command::ListKey(panel, ..)) => {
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
        let cursor = app.panels.get(panel)?.list()?.cursor.as_ref();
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
        source.document.as_ref()?.action(key?, None)
    }

    fn rebuild(
        &mut self,
        draw: &Draw,
        app: &mut App,
        width: u16,
        height: u16,
        cell: Option<(u16, u16)>,
    ) -> Result<Table> {
        let (lua, lent) = (draw.lua, draw.lent);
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
        let mut layout: Vec<_> = layout_nodes(app, tree, width, height, draw)?
            .into_iter()
            .map(|(node, bounds)| (node, bounds, LayoutSlot::default()))
            .collect();
        layout.reverse();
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
            if !matches!(&leaf,Leaf::Text{..} if bounds.height == 0) {
                check_bounds(bounds)?;
            }
            match leaf {
                Leaf::Responsive(render, depth) => {
                    let child = lent.get::<Function>("track")?.call::<Table>((
                        false,
                        render,
                        bounds.width,
                        bounds.height,
                    ))?;
                    let tree = parse_node(app, child, &mut seen, depth + 1)?;
                    for (node, rect) in layout_in(app, tree, bounds, draw)?.into_iter().rev() {
                        layout.push((node, rect, slot));
                    }
                }
                Leaf::Overlay(children) => {
                    let [base, front] = *children;
                    layout.push((Leaf::Raised(Box::new(front)), bounds, slot));
                    for (child, rect) in layout_in(app, base, bounds, draw)?.into_iter().rev() {
                        layout.push((child, rect, slot));
                    }
                }
                Leaf::Raised(front) => {
                    let area = bounds.overlay();
                    let slot = app.layout_overlay(slot, area, bounds);
                    for (child, rect) in layout_in(app, *front, area, draw)?.into_iter().rev() {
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
                        (_, size) => SplitSize::Cells(size.resolve(available)),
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
                        for (child, rect) in layout_in(app, node, area, draw)?.into_iter().rev() {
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
                        app.reveal_resource(&key, root).map_err(resource_error)?;
                    }
                    let id = app
                        .mount_group(root, key.clone(), title, follow, bounds, slot)
                        .map_err(resource_error)?;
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
            if owner.is_some() && !matches!(&leaf,Leaf::Text{..} if bounds.height == 0) {
                check_bounds(bounds)?;
            }
            let mut document = None;
            let mut styled = None;
            let mut decoration = None;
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
                    let children = layout_window(app, node, &mut seen, id, bounds, draw)?;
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
                        frame: None,
                        decoration: None,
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
                Leaf::Frame(key, frame) => {
                    decoration = Some(naive_ui::PaneContent::Frame(frame));
                    let key =
                        owner.map_or_else(|| PanelKey::global(&key), |w| PanelKey::window(w, &key));
                    (app.panels.text(key, String::new(), None, false), None)
                }
                Leaf::Rule(key) => {
                    decoration = Some(naive_ui::PaneContent::Rule);
                    let key =
                        owner.map_or_else(|| PanelKey::global(&key), |w| PanelKey::window(w, &key));
                    (app.panels.text(key, String::new(), None, false), None)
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
                    spec,
                    scroll,
                    dim_with,
                } => {
                    dims = dim_with;
                    let panel_key = match owner {
                        Some(w) => PanelKey::window(w, key),
                        None => PanelKey::global(key),
                    };
                    let count = spec.line_count();
                    if scroll && count.is_none() {
                        return Err(Error::runtime("Scrolling requires a string"));
                    }
                    styled = Some(spec);
                    (app.panels.text(panel_key, title, count, scroll), None)
                }
                Leaf::Input(spec) => {
                    let id = if let Some(session) = spec.draft {
                        if !drafts.insert(session) {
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
                frame: None,
                decoration,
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
                        frame: None,
                        decoration: None,
                        text: Some(Box::new(TextSpec::new(Value::Table(lines.raw_get(i + 1)?)))),
                        dim_with: None,
                        bounds,
                        document: None,
                        actions: None,
                        input: None,
                    });
                }
            }
        }
        for i in 0..sources.len() {
            let frame = &sources[i];
            if let Some(naive_ui::PaneContent::Frame(view)) = &frame.decoration
                && let Some(key) = &view.target
            {
                let owner = app.panels.get(frame.id).and_then(|panel| panel.owner);
                let target = sources
                    .iter()
                    .position(|s| {
                        s.input.is_some()
                            && app
                                .panels
                                .get(s.id)
                                .is_some_and(|p| p.owner == owner && p.local_key() == Some(key))
                    })
                    .ok_or_else(|| Error::runtime("Missing frame target input"))?;
                sources[target].frame = Some((frame.bounds, view.margin_top));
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
            if let Some(view) = &panel.view() {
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
            let bound = match app.panels.get(id).and_then(|p| p.input()) {
                Some(naive_client::InputBuffer::Draft(s)) => Some(ResourceId::Draft(*s)),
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
                let width = doc.inner_width(source.bounds)?;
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
                source
                    .decoration
                    .clone()
                    .unwrap_or(naive_ui::PaneContent::Surface)
            };
            self.panes.push(Pane {
                frame: source.frame,
                id,
                bounds,
                content,
            });
        }
        Ok(())
    }
}

pub(super) fn error_text(message: &str) -> naive_ui::StyledText {
    naive_ui::StyledText {
        lines: vec![naive_ui::Line {
            graphics: vec![],
            spans: vec![Span {
                text: message.replace(char::is_control, " "),
                style: "warning".into(),
                ..Default::default()
            }],
            background: None,
        }],
        clickable: vec![false],
        ..Default::default()
    }
}

pub(crate) fn resource_error(error: naive_client::ResourceError) -> mlua::Error {
    use naive_client::ResourceError::*;
    mlua::Error::runtime(match error {
        Draft => "Use ui.input for a draft",
        TerminalExited => "Terminal has exited",
        Unavailable => "Session is unavailable",
        AlreadyVisible => "Terminal already visible",
        Closed => "Window closed",
    })
}
