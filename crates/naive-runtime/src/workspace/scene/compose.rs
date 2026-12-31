use super::{TextSource, turn_error};
use crate::Runtime;
use crate::runtime::{FrameState, rendering};
use crate::workspace::rows::png;
use crate::workspace::{lend, transcript};
use mlua::{Function, Result, Table, Value};
use naive_client::{App, PanelKey, ResourceId, RunId, Setup};
use naive_ui::{Bounds, DraftCursor, FloatView, Pane, Span, Workspace};
use std::collections::HashSet;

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
        visible: &mut std::collections::BTreeMap<String, naive_ui::VisibleGraphic>,
    ) {
        if visible.is_empty() && !self.had_visible_graphics {
            return;
        }
        self.had_visible_graphics = !visible.is_empty();
        let result = rendering(&self.lua, || {
            let rows = self.lua.create_table_with_capacity(0, visible.len())?;
            for (key, entry) in visible {
                let mut missing = false;
                let mut animated = entry.animated;
                if entry.pending {
                    if let Some(data) = naive_media::graphic(key) {
                        entry.resolved = Some(std::sync::Arc::new(png(key.clone(), data)));
                    } else {
                        missing = true;
                    }
                }
                if !missing && !animated {
                    animated = naive_media::graphic_animated(key);
                }
                let info = self.lua.create_table_with_capacity(0, 2)?;
                info.raw_set("missing", missing)?;
                info.raw_set("animated", animated)?;
                rows.raw_set(key.as_str(), info)?;
            }
            self.lent
                .get::<Function>("image_visibility")?
                .call::<()>(rows)
        });
        if let Err(error) = result {
            app.notify(format!("Lua · {error}"));
        }
    }

    fn float(&mut self, app: &mut App, width: u16, height: u16) -> Option<FloatView> {
        let spec = self.float.as_mut()?;
        let elapsed_ms = self.started.elapsed().as_millis() as u64;
        rendering(&self.lua, || {
            spec.compose(
                &self.lua,
                &self.lent,
                app,
                (width, height),
                self.cell,
                elapsed_ms,
            )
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

    fn fill_history(&self, app: &App) -> Option<naive_client::Command> {
        let session = app.current()?;
        if !session.has_older()
            || session.pagination.loading_older
            || session.pagination.older_failed
        {
            return None;
        }
        let limit = self
            .scene
            .panes
            .iter()
            .filter_map(|pane| {
                let doc = pane.document()?;
                let height = usize::from(pane.bounds.height);
                if app.panels.window(pane.id).is_none()
                    || app.window_session(pane.id)?.id != session.id
                    || doc.top != 0
                    || doc.following && doc.rows.len() >= height
                {
                    return None;
                }
                let free = height.saturating_sub(doc.rows.len()).max(1);
                Some(
                    (free * session.turns.len())
                        .div_ceil(doc.rows.len().max(1))
                        .clamp(1, 8),
                )
            })
            .max()?;
        Some(naive_client::Command::FillHistory {
            session: session.id,
            revision: session.history_revision,
            limit,
        })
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
                || scene.panes.iter().filter_map(Pane::input).any(|input| {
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
            Some(Setup::Running { since, .. }) => {
                Some(since.elapsed().unwrap_or_default().as_secs())
            }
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
        if app.float().is_none()
            && !scene.document_redraws.is_empty()
            && scene.size == size
            && !scene.data_dirty
            && !scene.rows_dirty
        {
            let now = std::time::Instant::now();
            let mut due_panel = None;
            let mut due_count = 0usize;
            for (&id, &due) in &scene.document_redraws {
                if due <= now {
                    due_panel = Some(id);
                    due_count += 1;
                }
            }
            if due_count > 0 {
                scene.rows_dirty = true;
                scene.redraw_only = true;
                scene.reader_dirty = (due_count == 1).then(|| due_panel.unwrap());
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
                    scene.redraw_only = false;
                }
                scene.data_dirty &= scene.size == size;
                let mut layout = (scene.size != size)
                    .then(|| {
                        rendering(lua, || {
                            scene.rebuild(lua, &self.lent, app, width, height, self.cell)
                        })
                    })
                    .transpose()?;
                if !scene.redraw_only {
                    scene.prepare(lua, &self.lent, app)?;
                }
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
            scene.redraw_only = false;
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
                    content: naive_ui::PaneContent::Panel,
                    id,
                    bounds: Bounds {
                        x: 0,
                        y,
                        width,
                        height,
                    },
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
            status_pane.content = naive_ui::PaneContent::Text(emergency_status_text(app));
        }
        let vim = scene.modal_input(app.panel());
        for (source, pane) in scene.sources.iter().zip(&mut scene.panes) {
            if let Some(text) = scene.footers.remove(&source.id) {
                pane.content = naive_ui::PaneContent::Text(text);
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
                pane.content = naive_ui::PaneContent::Text(result.unwrap_or_else(|error| {
                    if matches!(spec, TextSource::Turn(..)) {
                        return turn_error(error);
                    }
                    app.notify(format!("Lua · {error}"));
                    FrameState::sync(&self.lua, app, None);
                    Default::default()
                }));
            }
            if let naive_ui::PaneContent::Text(text) = &mut pane.content {
                text.dim_with.clone_from(&source.dim_with);
            }
        }
        let shown: HashSet<RunId> = scene
            .visible_panels()
            .filter_map(|id| Some(app.window_session(id)?.latest()?.id))
            .collect();
        scene.visible_runs.retain(|run, _| shown.contains(run));
        if !scene.document_redraws.is_empty() {
            let now = std::time::Instant::now();
            for pane in &mut scene.panes {
                if let naive_ui::PaneContent::Document(doc) = &mut pane.content
                    && let Some(&due) = scene.document_redraws.get(&pane.id)
                {
                    doc.redraw_after = Some(
                        due.saturating_duration_since(now)
                            .max(std::time::Duration::from_millis(1)),
                    );
                }
            }
        }
        FrameState::sync_panes(&self.lua, app, &scene.panes);
        &scene.panes
    }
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
