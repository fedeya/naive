use crate::workspace::lend;
use mlua::{Function, Lua, Table, Value};
use naive_client::{App, Direction, LiveTerminal, Panels};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Render(pub(super) Vec<(Function, Value, Value)>);

pub(super) struct FrameClock {
    pub(super) started: std::time::Instant,
    pub(super) frozen: Option<u64>,
}

impl FrameClock {
    pub(super) fn now_ms(&self) -> u64 {
        self.frozen
            .unwrap_or_else(|| self.started.elapsed().as_millis() as u64)
    }
}

pub(crate) fn rendering<T>(lua: &Lua, draw: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
    if lua.app_data_ref::<Render>().is_some() {
        return draw();
    }
    let froze = if let Some(mut clock) = lua.app_data_mut::<FrameClock>()
        && clock.frozen.is_none()
    {
        clock.frozen = Some(clock.started.elapsed().as_millis() as u64);
        true
    } else {
        false
    };
    lua.set_app_data(Render::default());
    let result = draw();
    let requests = lua.remove_app_data::<Render>();
    if froze && let Some(mut clock) = lua.app_data_mut::<FrameClock>() {
        clock.frozen = None;
    }
    let requests = requests.ok_or_else(|| mlua::Error::runtime("missing render state"))?;
    let output = result?;
    for (publish, key, value) in requests.0 {
        publish.call::<()>((key, value))?;
    }
    Ok(output)
}

pub(super) fn outside_render(lua: &Lua, operation: &str) -> mlua::Result<()> {
    if lua.app_data_ref::<Render>().is_some() {
        return Err(mlua::Error::runtime(format!(
            "{operation} is unavailable during render. Use an action or a data loader"
        )));
    }
    Ok(())
}
/// The live terminals as Lua sees them during a call.
pub(crate) struct Terminals {
    pub(super) live: Vec<LiveTerminal>,
    pub(super) focused: Option<usize>,
}

impl Terminals {
    pub fn new(app: &App) -> Self {
        let focused = app.focused_terminal().map(|t| t.resource);
        Self {
            live: app.terminals().to_vec(),
            focused: app
                .terminals()
                .iter()
                .position(|t| Some(t.resource) == focused),
        }
    }
}

/// Whether there is a panel on each side, indexed by direction.
pub(super) struct Neighbors(pub(super) [bool; 4]);

impl Neighbors {
    fn new(app: &App) -> Self {
        use Direction::*;
        let mut sides = [false; 4];
        for side in [Left, Down, Up, Right] {
            sides[side as usize] = app.neighbor(side).is_some();
        }
        Self(sides)
    }
}

pub(super) fn direction(name: &str) -> mlua::Result<Direction> {
    Ok(match name {
        "left" => Direction::Left,
        "down" => Direction::Down,
        "up" => Direction::Up,
        "right" => Direction::Right,
        _ => return Err(mlua::Error::runtime("expected left, down, up or right")),
    })
}

pub(crate) struct PaneBoundsEntry {
    pub key: Option<naive_client::PanelKey>,
    pub bounds: naive_ui::Bounds,
    pub focused: bool,
    pub margin_top: u8,
    pub inset: u16,
}

pub(crate) struct FrameState {
    pub(super) panel: naive_client::PanelId,
    float: Option<naive_client::FloatId>,
    pub(super) base: naive_ui::EffectiveMode,
    pub(super) mode: naive_ui::EffectiveMode,
    pub(super) title: String,
    pub(super) terminal: Option<u64>,
    pub(super) notice: Option<String>,
    pub(super) draft_cursor: naive_ui::DraftCursor,
    pub(super) panes: Vec<PaneBoundsEntry>,
}

impl FrameState {
    pub fn sync(lua: &Lua, app: &App, editor: Option<naive_ui::EffectiveMode>) {
        let panel = app.panel();
        let float = app.float().map(|f| f.id());
        let base = naive_ui::EffectiveMode::current(app);
        let mut state = lua.remove_app_data::<Self>().unwrap_or(Self {
            panel,
            float,
            base,
            mode: base,
            title: String::new(),
            terminal: None,
            notice: None,
            draft_cursor: naive_ui::DraftCursor::Inactive,
            panes: Vec::new(),
        });
        if (state.panel, state.float, state.base) != (panel, float, base) {
            state.panel = panel;
            state.float = float;
            state.base = base;
            state.mode = base;
        }
        if let Some(mode) = editor {
            state.mode = mode;
        }
        state.title.clear();
        if let Some(panel) = app.panels.get(panel) {
            state.title.push_str(&panel.title);
        }
        state.terminal = app.focused_terminal().and_then(|t| match t.resource {
            naive_client::ResourceId::Terminal(id) => Some(id),
            _ => None,
        });
        if state.notice.as_deref() != app.notice() {
            state.notice = app.notice().map(str::to_owned);
        }
        lua.set_app_data(state);
    }

    pub fn sync_cursor(lua: &Lua, cursor: naive_ui::DraftCursor) {
        if let Some(mut state) = lua.app_data_mut::<Self>() {
            state.draft_cursor = cursor;
        }
    }

    pub fn sync_panes(lua: &Lua, app: &App, panes: &[naive_ui::Pane]) {
        if let Some(mut state) = lua.app_data_mut::<Self>() {
            let focused = app.panel();
            state.panes.clear();
            state.panes.extend(panes.iter().map(|pane| {
                let (margin_top, inset) = pane
                    .input()
                    .map_or((0, 0), |input| (input.margin_top, input.inset()));
                PaneBoundsEntry {
                    key: app.panels.get(pane.id).and_then(|p| p.key.clone()),
                    bounds: pane.bounds,
                    focused: pane.id == focused,
                    margin_top,
                    inset,
                }
            }));
        }
    }
}

/// Let Lua read the client until the call returns.
pub(crate) fn with_client<R>(
    lua: &Lua,
    lent: &Table,
    app: &mut App,
    call: impl FnOnce() -> mlua::Result<R>,
) -> mlua::Result<R> {
    if let Some(current) = app.current() {
        lua.set_app_data(current.directory.clone());
    }
    FrameState::sync(lua, app, None);
    lua.set_app_data(Terminals::new(app));
    lua.set_app_data(Neighbors::new(app));
    lua.set_app_data(std::mem::take(&mut app.panels));
    let result = lend(lua, lent, app, call);
    lua.remove_app_data::<PathBuf>();
    lua.remove_app_data::<Terminals>();
    lua.remove_app_data::<Neighbors>();
    app.panels = lua.remove_app_data::<Panels>().unwrap();
    result
}
pub(super) fn image_rows(
    lua: &Lua,
    (source, bounds, rows, cell): (Table, Value, Value, Option<Table>),
) -> mlua::Result<Table> {
    use mlua::FromLua;
    let exact = matches!(bounds, Value::Table(_));
    let (columns, rows, cell) = if let Value::Table(slot) = bounds {
        let dimension = |key| match slot.get(key)? {
            Value::Integer(n @ 1..=1000) => Ok(n as u32),
            _ => Err(mlua::Error::runtime(
                "expected slot dimensions from 1 to 1000",
            )),
        };
        (
            dimension("width")?,
            dimension("height")?,
            Option::<Table>::from_lua(rows, lua)?,
        )
    } else {
        (u32::from_lua(bounds, lua)?, u32::from_lua(rows, lua)?, cell)
    };
    if columns == 0 || rows == 0 {
        return Err(mlua::Error::runtime("Invalid image body"));
    }
    let mut image = crate::workspace::parse_thumbnail(&source)?;
    if let Some(cell) = cell {
        let dimension = |name: &str| {
            cell.get::<Value>(name)?
                .as_integer()
                .and_then(|n| u16::try_from(n).ok())
                .filter(|&n| n > 0)
                .ok_or_else(|| {
                    mlua::Error::runtime(format!(
                        "Expected cell.{name} to be an integer from 1 to 65535"
                    ))
                })
        };
        image.cell = (dimension("width")?, dimension("height")?);
    }
    let lines = lua.create_table()?;
    let strips = if exact {
        image.exact(columns as u16, rows as u16)
    } else {
        image.fit(columns, rows)
    };
    for pixels in strips {
        let line = lua.create_table()?;
        line.set("width", pixels.cells.len())?;
        line.set(
            "pixels",
            lua.create_any_userdata(std::sync::Arc::new(pixels))?,
        )?;
        lines.raw_push(line)?;
    }
    Ok(lines)
}

/// Shorten by whole graphemes. The end of a path identifies it, so that side
/// can stay.
pub(super) fn truncate(text: &str, width: usize, from_start: bool) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    if text.width() <= width {
        return text.into();
    }
    let mut left = width.saturating_sub(1);
    let mut fits = |part: &&str| {
        let cells = part.width();
        let fits = cells <= left;
        left = if fits { left - cells } else { 0 };
        fits
    };
    if width == 0 {
        String::new()
    } else if from_start {
        let mut kept: Vec<_> = text.graphemes(true).rev().take_while(&mut fits).collect();
        kept.push("…");
        kept.into_iter().rev().collect()
    } else {
        let mut kept: String = text.graphemes(true).take_while(&mut fits).collect();
        kept.push('…');
        kept
    }
}
