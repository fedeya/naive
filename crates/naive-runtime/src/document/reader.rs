use super::*;
use layout::Layout;
use store::Store;

#[derive(Clone, PartialEq)]
pub(super) struct Point {
    pub row: usize,
    pub byte: usize,
}
impl Point {
    pub fn read(t: Table) -> Result<Self> {
        Ok(Self {
            row: t.get::<usize>("index")? - 1,
            byte: t.get("byte")?,
        })
    }
}
impl Layout {
    pub fn start(&self, row: usize) -> Point {
        Point {
            row,
            byte: self.row(row).1.byte,
        }
    }
    pub fn key(&self, row: usize) -> i64 {
        self.token + row as i64
    }
    pub fn index(&self, key: i64) -> Option<usize> {
        let i = usize::try_from(key.checked_sub(self.token)?).ok()?;
        (i < self.source.rows()).then_some(i)
    }
    pub fn point(&self, lua: &Lua, p: &Point) -> Result<Table> {
        let (part, r) = self.row(p.row);
        let t = lua.create_table()?;
        t.set("item", &*part.item.id)?;
        t.set("line", part.item.lines[r.line].id.as_str())?;
        t.set("byte", p.byte)?;
        t.set("index", p.row + 1)?;
        Ok(t)
    }
    pub fn locate(&self, item: &str, line: &str, byte: usize, strip: bool) -> Option<Point> {
        let i = *self.ids.get(item)?;
        let p = &self.parts[i];
        let row = self.source.segment_start(i).0;
        let n = p.item.lines.iter().position(|l| l.id == line)?;
        if n >= p.source.lines() {
            return (strip && p.item.limit.is_some()).then(|| self.start(row + p.rows.len() - 1));
        }
        let start = p.source.first_row(n);
        let (offset, byte) = p.source.position(p.source.offset(start, byte)?);
        Some(Point {
            row: row + offset,
            byte,
        })
    }
    fn restore(&self, old: &Self, point: &Point) -> Option<Point> {
        if std::ptr::eq(self, old) {
            let offset = self.source.offset(point.row, point.byte)?;
            let (row, byte) = self.source.position(offset);
            return Some(Point { row, byte });
        }
        let (p, r) = old.row(point.row);
        self.locate(
            &p.item.id,
            &p.item.lines[r.line].id,
            point.byte,
            self.revision == old.revision,
        )
    }
    fn first(&self, id: &str) -> Option<Point> {
        Some(self.start(self.source.segment_start(*self.ids.get(id)?).0))
    }
}

#[derive(Default, Clone)]
pub(super) struct Motion {
    pub cursor: Option<Point>,
    pub anchor: Option<Point>,
    shape: Option<Shape>,
    pub find: Option<(char, char)>,
    pub goal: Option<(bool, usize)>,
    pub column: bool,
}
fn find(value: Option<String>) -> Option<(char, char)> {
    let s = value?;
    let mut chars = s.chars();
    Some((chars.next()?, chars.next()?))
}
impl Motion {
    fn read(t: &Table) -> Result<Self> {
        Ok(Self {
            cursor: t
                .get::<Option<Table>>("cursor")?
                .map(Point::read)
                .transpose()?,
            anchor: t
                .get::<Option<Table>>("anchor")?
                .map(Point::read)
                .transpose()?,
            shape: match t.get::<Option<String>>("shape")?.as_deref() {
                Some("line") => Some(Shape::Line),
                Some("block") => Some(Shape::Block),
                Some(_) => Some(Shape::Character),
                None => None,
            },
            find: find(t.get("find")?),
            goal: t
                .get::<Option<usize>>("goal")?
                .map(|g| (t.get::<bool>("display").unwrap_or(false), g)),
            column: t.get("column")?,
        })
    }
}

#[derive(Default)]
pub(super) struct Pending {
    motion: Option<Motion>,
    reveal: Option<Point>,
    folds: HashMap<String, bool>,
    follow: Option<bool>,
}

pub(super) struct Reader {
    pub(super) layout: Rc<Layout>,
    pub(super) state: Motion,
    pub(super) top: Option<Point>,
    scrolled: bool,
    follow: bool,
    initial: Option<bool>,
    folds: Rc<HashMap<String, bool>>,
    navigation: Option<Table>,
    pending: Pending,
    moved: bool,
}
impl Reader {
    pub(super) fn cursor(&self) -> Option<usize> {
        let p = self.state.cursor.as_ref()?;
        self.layout.source.offset(p.row, p.byte)
    }
    pub(super) fn anchor(&self) -> Option<usize> {
        let p = self.state.anchor.as_ref()?;
        self.layout.source.offset(p.row, p.byte)
    }
    pub(super) fn selection(&self, at: usize) -> Option<Selection> {
        Some(self.layout.source.visual(
            self.anchor()?,
            at,
            self.state.shape.unwrap_or(Shape::Character),
        ))
    }
    pub(super) fn mount(
        store: &Store,
        old: Option<&Self>,
        opts: Table,
        token: i64,
    ) -> Result<Self> {
        if opts.get::<usize>("width")? == 0 || opts.get::<usize>("height")? == 0 {
            return Err(Error::runtime("expected a nonempty viewport"));
        }
        let navigation = opts.get::<Option<Table>>("navigate")?;
        let transfer = opts.get::<bool>("transfer")?;
        let jump = navigation
            .as_ref()
            .filter(|n| transfer || Some(*n) != old.and_then(|r| r.navigation.as_ref()));
        let reset = jump
            .map(|j| j.get::<bool>("reset"))
            .transpose()?
            .unwrap_or(false);
        let mut folds = if reset {
            Rc::default()
        } else {
            old.map(|r| Rc::clone(&r.folds)).unwrap_or_default()
        };
        let pending = old.map(|r| &r.pending);
        let mut changed = reset || transfer;
        if !reset
            && let Some(p) = pending
            && !p.folds.is_empty()
        {
            Rc::make_mut(&mut folds).extend(p.folds.clone());
            changed = true;
        }
        if let Some(j) = jump
            && let Some(map) = j.get::<Option<Table>>("folds")?
        {
            for pair in map.pairs::<String, Value>() {
                let (k, Value::Boolean(v)) = pair? else {
                    return Err(Error::runtime("expected a fold state"));
                };
                Rc::make_mut(&mut folds).insert(k, v);
                changed = true;
            }
        }
        let prior = old.map(|o| &o.layout);
        let filter = opts.get("filter")?;
        let width: usize = opts.get("width")?;
        let cell = opts
            .get::<Option<Table>>("cell")?
            .map(|c| Ok::<_, Error>((c.get("width")?, c.get("height")?)))
            .transpose()?;
        let layout = if let Some(l) = prior
            && !changed
            && l.width == width
            && l.cell == cell
            && l.revision == store.revision
            && l.filter == filter
        {
            Rc::clone(l)
        } else {
            Rc::new(Layout::build(
                store,
                prior.map(Rc::as_ref),
                &folds,
                &opts,
                filter,
                token,
            )?)
        };
        let cursor = opts.get::<Option<i64>>("cursor")?;
        let anchor = opts.get::<Option<i64>>("anchor")?;
        let wheel = opts.get::<Option<isize>>("wheel")?.unwrap_or_default();
        let height = opts.get::<usize>("height")?;
        let motion = pending.and_then(|p| p.motion.as_ref());
        let mut state = motion
            .or_else(|| old.map(|r| &r.state))
            .cloned()
            .unwrap_or_default();
        let mut moved = motion.is_some();
        if motion.is_none()
            && let Some(l) = prior
            && let Some(row) = cursor.and_then(|id| l.index(id))
        {
            if state.cursor.as_ref().map(|p| p.row) != Some(row) {
                state.cursor = Some(l.start(row));
                moved = true
            }
            if state.anchor.as_ref().map(|p| l.key(p.row)) != anchor {
                state.anchor = anchor.and_then(|id| l.index(id)).map(|i| l.start(i));
                moved = true
            }
        }
        let target = jump
            .map(|j| j.get::<Option<String>>("item"))
            .transpose()?
            .flatten()
            .and_then(|id| layout.first(&id));
        let initial = opts.get::<Option<bool>>("follow")?;
        let mut follow = old
            .filter(|r| r.initial == initial)
            .map_or(initial.unwrap_or(false), |r| r.follow);
        if moved || target.is_some() || pending.is_some_and(|p| p.reveal.is_some()) {
            follow = false
        }
        if let Some(v) = pending.and_then(|p| p.follow) {
            follow = v
        }
        let count = layout.source.rows();
        let last = count.saturating_sub(height);
        let mut scrolling = wheel != 0;
        let mut top = None;
        if count > 0 {
            let restore = |p: &Point| layout.restore(prior?, p);
            let previous = old.and_then(|r| r.top.as_ref()).and_then(restore);
            let mut start = previous.as_ref().map_or(0, |p| p.row.min(last));
            let current = state.cursor.as_ref().and_then(restore);
            let mut mark = state.anchor.as_ref().and_then(restore);
            if let (Some(c), Some(a), Some(before), Some(x), Some(y)) =
                (&current, &mark, prior, &state.cursor, &state.anchor)
                && (changed || before.revision != layout.revision || before.filter != layout.filter)
            {
                let (i, j) = (
                    layout.source.line_number(c.row),
                    layout.source.line_number(a.row),
                );
                let (u, v) = (
                    before.source.line_number(x.row),
                    before.source.line_number(y.row),
                );
                if i.abs_diff(j) != u.abs_diff(v)
                    || (0..=i.abs_diff(j)).any(|d| !layout.same(i.min(j) + d, before, u.min(v) + d))
                {
                    mark = None
                }
            }
            let mut pos = if follow {
                mark = None;
                start = last;
                layout.start(count - 1)
            } else if let Some(t) = target {
                mark = None;
                t
            } else if let Some(c) = current {
                c
            } else {
                mark = None;
                state
                    .cursor
                    .as_ref()
                    .and_then(|p| {
                        let key = &prior?.row(p.row).0.item.id;
                        layout.first(layout.hidden.get(key).unwrap_or(key))
                    })
                    .unwrap_or_else(|| {
                        layout.start(state.cursor.as_ref().map_or(0, |p| p.row.min(count - 1)))
                    })
            };
            let reveal = pending.and_then(|p| p.reveal.as_ref()).and_then(restore);
            let show = |start: usize, row: usize| {
                start
                    .min(row)
                    .max((row + 1).saturating_sub(height))
                    .min(last)
            };
            if let Some(p) = &reveal {
                start = show(start, p.row)
            }
            let before_wheel = start;
            start = start.saturating_add_signed(wheel).min(last);
            if start != before_wheel {
                follow = false;
            }
            if reveal.is_some()
                || mark.is_some() && (scrolling || !moved && old.is_some_and(|o| o.scrolled))
            {
                scrolling = true
            } else if scrolling {
                let visible = pos.row.clamp(start, start + height - 1);
                if visible != pos.row {
                    pos = layout.start(visible)
                }
            } else {
                start = show(start, pos.row)
            }
            top = Some(
                previous
                    .filter(|p| p.row == start)
                    .unwrap_or_else(|| layout.start(start)),
            );
            state.cursor = Some(pos);
            state.anchor = mark;
        } else {
            state.cursor = None;
            state.anchor = None
        }
        if state.anchor.is_none() {
            state.shape = None;
            scrolling = false
        }
        if motion.is_none() && (moved || scrolling || prior.is_none_or(|p| !Rc::ptr_eq(p, &layout)))
        {
            state.goal = None
        }
        Ok(Self {
            layout,
            state,
            top,
            follow,
            initial,
            scrolled: scrolling,
            folds,
            navigation,
            pending: Pending::default(),
            moved: motion.is_none() && moved,
        })
    }
    pub(super) fn state(&self, lua: &Lua) -> Result<Table> {
        let t = lua.create_table()?;
        for (k, p) in [
            ("cursor", &self.state.cursor),
            ("anchor", &self.state.anchor),
            ("top", &self.top),
        ] {
            if let Some(p) = p {
                t.set(k, self.layout.point(lua, p)?)?
            }
        }
        t.set(
            "selected",
            self.state.cursor.as_ref().map(|p| self.layout.key(p.row)),
        )?;
        t.set(
            "marked",
            self.state.anchor.as_ref().map(|p| self.layout.key(p.row)),
        )?;
        t.set("shape", self.state.shape.map(name))?;
        t.set("column", self.state.column)?;
        t.set("find", self.state.find.map(|(d, c)| format!("{d}{c}")))?;
        t.set("moved", self.moved)?;
        t.set("follow", self.follow)?;
        t.set("token", self.layout.token)?;
        Ok(t)
    }
}
impl Layout {
    fn address(&self, p: &Table) -> Result<(usize, usize, usize)> {
        let item = p.get::<String>("item")?;
        let line = p.get::<String>("line")?;
        let Value::Integer(byte) = p.get("byte")? else {
            return Err(Error::runtime("invalid byte"));
        };
        let byte = usize::try_from(byte).map_err(|_| Error::runtime("invalid byte"))?;
        let point = self
            .locate(&item, &line, byte, false)
            .ok_or_else(|| Error::runtime("unknown position"))?;
        let n = self.source.line_number(point.row);
        if !self.source.text(n).is_char_boundary(byte) {
            return Err(Error::runtime("invalid byte"));
        }
        Ok((point.row, n, byte))
    }

    /// Whether the lines between two positions, and the items they belong to,
    /// are still the ones `old` showed.
    fn covers(&self, old: &Self, a: &Table, z: &Table) -> Result<bool> {
        let lines = |layout: &Self| -> Result<_> {
            let (_, a, _) = layout.address(a)?;
            let (_, z, _) = layout.address(z)?;
            Ok((a.min(z), a.max(z)))
        };
        let (Ok((first, last)), Ok((start, end))) = (lines(self), lines(old)) else {
            return Ok(false);
        };
        Ok(last - first == end - start
            && (0..=last - first).all(|d| self.unchanged(first + d, old, start + d)))
    }

    fn position(&self, lua: &Lua, n: usize, byte: usize) -> Result<Table> {
        let (item, i, text) = self.logical(n);
        if !text.is_char_boundary(byte) {
            return Err(Error::runtime("invalid byte"));
        }
        let t = lua.create_table()?;
        t.set("item", &*item.id)?;
        t.set("line", item.lines[i].id.as_str())?;
        t.set("byte", byte)?;
        Ok(t)
    }

    fn slice(&self, a: Table, z: Table) -> Result<String> {
        let (_, first, lo) = self.address(&a)?;
        let (_, last, hi) = self.address(&z)?;
        let mut out = String::new();
        for n in first..=last {
            let text = self.source.text(n);
            let start = if n == first { lo } else { 0 };
            let end = if n == last { hi } else { text.len() };
            if n > first {
                out.push('\n')
            }
            if out.len() + end.saturating_sub(start) > 65536 {
                return Err(Error::runtime("slice exceeds 64 KiB"));
            }
            if start < end {
                out.push_str(&text[start..end])
            }
        }
        Ok(out)
    }
}
impl UserData for Reader {
    fn add_methods<M: mlua::UserDataMethods<Self>>(m: &mut M) {
        m.add_method("copy", |_, r, ()| {
            Ok(r.cursor()
                .and_then(|at| r.selection(at))
                .map(|s| r.layout.source.copy(&s)))
        });
        m.add_method("offset", |_, r, p: Table| {
            let (row, _, byte) = r.layout.address(&p)?;
            r.layout
                .source
                .checked_offset(row, byte)
                .ok_or_else(|| Error::runtime("invalid grapheme position"))
        });
        m.add_method("state", |lua, r, ()| r.state(lua));
        m.add_method("requested", |_, r, j: Table| {
            Ok(Some(&j) != r.navigation.as_ref())
        });
        m.add_method("valid", |_, r, ()| {
            Ok(r.pending.motion.is_none()
                && r.pending.folds.is_empty()
                && r.pending.follow.is_none())
        });
        m.add_method_mut("commit", |_, r, t: Table| {
            if let Some(m) = t.get::<Option<Table>>("motion")? {
                r.pending.motion = Some(Motion::read(&m)?)
            }
            if let Some(map) = t.get::<Option<HashMap<String, bool>>>("folds")? {
                r.pending.folds.extend(map)
            }
            r.pending.reveal = t
                .get::<Option<Table>>("reveal")?
                .map(Point::read)
                .transpose()?;
            if let Some(v) = t.get("follow")? {
                r.pending.follow = Some(v)
            }
            Ok(())
        });
        m.add_method_mut("find", |_, r, s: Option<String>| {
            r.state.find = find(s);
            Ok(())
        });
        m.add_method("fold", |_, r, id: String| {
            Ok(r.layout
                .ids
                .get(id.as_str())
                .map(|&i| {
                    let p = &r.layout.parts[i];
                    (p.folded, p.foldable)
                })
                .unzip())
        });
        m.add_method("row", |lua, r, i: usize| r.row_table(lua, i));
        m.add_method("rows", |lua, r, ()| {
            let t = lua.create_table()?;
            for i in 1..=r.layout.source.rows() {
                t.raw_push(r.row_table(lua, i)?)?
            }
            Ok(t)
        });
        m.add_method("first", |_, r, id: String| {
            Ok(r.layout
                .ids
                .get(id.as_str())
                .map(|&i| r.layout.source.segment_start(i).1 + 1))
        });
        m.add_method("slice", |_, r, (a, z): (Table, Table)| r.layout.slice(a, z));
        m.add_method("advance", |lua, r, (p, delta): (Table, i64)| {
            if delta.unsigned_abs() > 65536 {
                return Err(Error::runtime("invalid offset"));
            }
            let l = &r.layout;
            let (_, mut n, b) = l.address(&p)?;
            let mut byte = b as i64 + delta;
            while byte < 0 {
                if n == 0 {
                    return Ok(None);
                }
                n -= 1;
                byte += l.source.text(n).len() as i64 + 1;
            }
            while n < l.source.lines() {
                let len = l.source.text(n).len() as i64;
                if byte <= len {
                    return l.position(lua, n, byte as usize).map(Some);
                }
                n += 1;
                byte -= len + 1;
            }
            Ok(None)
        });
        m.add_method("next_item", |lua, r, (p, count): (Table, usize)| {
            let l = &r.layout;
            let (row, _, _) = l.address(&p)?;
            let i = l.source.segment(row).0.saturating_add(count);
            if count == 0 || i >= l.parts.len() {
                return Ok(None);
            }
            l.position(lua, l.source.segment_start(i).1, 0).map(Some)
        });
        m.add_method("bounds", |lua, r, (id, count): (String, usize)| {
            let l = &r.layout;
            let Some(&i) = l.ids.get(id.as_str()) else {
                return Ok((None, None));
            };
            let first = l.source.segment_start(i).1;
            let j = i.saturating_add(count);
            let last = if j >= l.parts.len() || count == 0 {
                l.source.lines() - 1
            } else {
                l.source.segment_start(j).1 - 1
            };
            Ok((
                Some(l.position(lua, first, 0)?),
                Some(l.position(lua, last, l.source.text(last).len())?),
            ))
        });
        m.add_method("line", |lua, r, n: usize| {
            if n == 0 || n > r.layout.source.lines() {
                return Ok(None);
            }
            let (item, i, text) = r.layout.logical(n - 1);
            let t = lua.create_table()?;
            t.set("item", &*item.id)?;
            t.set("line", item.lines[i].id.as_str())?;
            t.set("text", text)?;
            Ok(Some(t))
        });
        m.add_method(
            "covers",
            |_, r, (old, a, z): (AnyUserData, Table, Table)| {
                r.layout.covers(&old.borrow::<Self>()?.layout, &a, &z)
            },
        );
        m.add_method("locate", |_, r, p: Table| Ok(r.layout.address(&p)?.0 + 1));
    }
}
impl Reader {
    pub(super) fn row_table(&self, lua: &Lua, i: usize) -> Result<Option<Table>> {
        if i == 0 || i > self.layout.source.rows() {
            return Ok(None);
        }
        let row = i - 1;
        let t = self.layout.point(lua, &self.layout.start(row))?;
        let (part, r) = self.layout.row(row);
        t.set("id", self.layout.key(row))?;
        t.set("number", self.layout.source.line_number(row) + 1)?;
        t.set("text", r.text.as_str())?;
        t.set("indent", r.indent)?;
        t.set("preview", r.preview)?;
        if let [s] = part.item.lines[r.line].spans.as_slice() {
            t.set("style", s.style.as_str())?
        }
        Ok(Some(t))
    }
}
