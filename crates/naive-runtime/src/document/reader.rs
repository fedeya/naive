use super::*;
use layout::Layout;
use store::Store;

#[derive(Clone, PartialEq)]
pub(super) struct Point {
    pub row: usize,
    pub byte: usize,
    strip: Option<usize>,
}
impl Point {
    pub fn read(t: Table) -> Result<Self> {
        Ok(Self {
            row: t.get::<usize>("index")? - 1,
            byte: t.get("byte")?,
            strip: None,
        })
    }
}
impl Layout {
    pub fn start(&self, row: usize) -> Point {
        Point {
            row,
            byte: self.row(row).1.byte,
            strip: None,
        }
    }
    pub fn key(&self, row: usize) -> i64 {
        self.token + row as i64
    }
    pub fn index(&self, key: i64) -> Option<usize> {
        let i = usize::try_from(key.checked_sub(self.token)?).ok()?;
        (i < self.source.rows()).then_some(i)
    }
    /// Whether the lines between two positions are the ones `old` had there.
    fn keeps(&self, old: &Self, new: [&Point; 2], was: [&Point; 2]) -> bool {
        let line = |l: &Self, p: &Point| l.source.line_number(p.row);
        let [i, j] = new.map(|p| line(self, p));
        let [u, v] = was.map(|p| line(old, p));
        i.abs_diff(j) == u.abs_diff(v)
            && (0..=i.abs_diff(j)).all(|d| self.same(i.min(j) + d, old, u.min(v) + d))
    }
    pub fn point(&self, lua: &Lua, p: &Point) -> Result<Table> {
        let (part, r) = self.row(p.row);
        let t = lua.create_table()?;
        t.set("item", &*part.item.id)?;
        t.set("line", part.item.lines[r.line].id.as_str())?;
        t.set("byte", p.byte)?;
        if let Some(block) = &part.item.table {
            t.set("source_byte", block.source_byte(r.line, p.byte))?;
        }
        if !r.media.is_empty() {
            let slots = lua.create_table()?;
            for slot in &r.media {
                let entry = lua.create_table()?;
                let id = match &part.item.table {
                    Some(block) => block.media[slot.index].spec.id.as_ref(),
                    None => part.item.lines[r.line]
                        .media
                        .as_ref()
                        .and_then(|m| m.id.as_ref()),
                };
                if let Some(id) = id {
                    entry.set("id", store::media_id(lua, id)?)?;
                }
                entry.set("column", slot.column)?;
                entry.set("width", slot.width)?;
                entry.set("height", slot.height)?;
                entry.set("row", slot.row)?;
                slots.push(entry)?;
            }
            t.set("media", slots)?;
        }
        t.set("index", p.row + 1)?;
        t.set("row_index", r.row_index)?;
        Ok(t)
    }
    pub fn locate(&self, item: &str, line: &str, byte: usize, strip: usize) -> Option<Point> {
        let i = *self.ids.get(item)?;
        let p = &self.parts[i];
        let row = self.source.segment_start(i).0;
        let n = if p.item.table.is_some() {
            let n = line.parse::<usize>().ok()?.checked_sub(1)?;
            if p.item.lines.get(n)?.id != line {
                return None;
            }
            n
        } else {
            p.item.lines.iter().position(|l| l.id == line)?
        };
        if n >= p.source.lines() {
            return None;
        }
        let start = p.source.first_row(n);
        if p.rows[start].row_index.is_some() {
            let end = if n + 1 == p.source.lines() {
                p.rows.len() - p.item.trailing_rows()
            } else {
                p.source.first_row(n + 1)
            };
            return Some(self.start(row + (start + strip).min(end - 1)));
        }
        let (offset, byte) = p.source.position(p.source.offset(start, byte)?);
        Some(Point {
            row: row + offset,
            byte,
            strip: None,
        })
    }
    /// Whether a cursor placed on this row stays on it. One on padding, a gap
    /// or a border moves to the text it belongs to.
    pub(super) fn holds(&self, row: usize) -> bool {
        let r = self.row(row).1;
        r.row_index.is_some()
            || self
                .source
                .offset(row, r.byte)
                .is_some_and(|at| self.source.position(at).0 == row)
    }
    fn restore(&self, old: &Self, point: &Point) -> Option<Point> {
        if std::ptr::eq(self, old) {
            let (part, r) = self.row(point.row);
            if r.row_index.is_some() || part.item.table.is_some() && !self.filler(point.row) {
                return Some(point.clone());
            }
            let offset = self.source.offset(point.row, point.byte)?;
            let (row, byte) = self.source.position(offset);
            return Some(Point {
                row,
                byte,
                strip: None,
            });
        }
        let (p, r) = old.row(point.row);
        self.locate(
            &p.item.id,
            &p.item.lines[r.line].id,
            point.byte,
            r.row_index.unwrap_or(1) - 1,
        )
    }
    /// Where a position of `old` belongs here. If its line is gone, return the
    /// start of the line that follows the gap, or of the last line, and which
    /// side of that line the gap is on.
    fn origin(&self, old: &Self, point: &Point) -> Option<(Point, Option<&'static str>)> {
        if let Some(p) = self.restore(old, point) {
            return Some((p, None));
        }
        let mut known: Option<(usize, HashMap<&str, usize>)> = None;
        for n in old.source.line_number(point.row)..old.source.lines() {
            let (item, line, _) = old.logical(n);
            let Some(&i) = self.ids.get(&item.id) else {
                continue;
            };
            let part = &self.parts[i];
            if known.as_ref().is_none_or(|k| k.0 != i) {
                let lines = part.item.lines.iter().enumerate();
                known = Some((i, lines.map(|(at, l)| (l.id.as_str(), at)).collect()));
            }
            let at = known.as_ref()?.1.get(item.lines[line].id.as_str());
            if let Some(&at) = at.filter(|&&at| at < part.source.lines()) {
                let first = self.source.segment_start(i).1;
                let row = self.source.first_row(first + at);
                return Some((self.start(row), Some("before")));
            }
        }
        let last = self.source.lines().checked_sub(1)?;
        Some((self.start(self.source.first_row(last)), Some("after")))
    }
    fn viewport_start(&self, row: usize) -> Point {
        let mut point = self.start(row);
        let (part, r) = self.row(row);
        if part.item.words && point.byte > 0 && r.row_index.is_none() && part.item.table.is_none() {
            let text = &part.item.lines[r.line].text;
            let spaces = r.text.len() - r.text.trim_start().len();
            if spaces < r.text.len()
                && text
                    .get(point.byte..point.byte + spaces)
                    .is_some_and(|s| s.trim().is_empty())
            {
                point.byte += spaces;
            }
        }
        point
    }

    fn restore_top(&self, old: &Self, point: &Point) -> Option<Point> {
        let (part, start, _) = old.source.segment(point.row);
        let item = &old.parts[part].item;
        if let Some(&i) = self.ids.get(&item.id) {
            let row = point.row - start;
            let base = self.source.segment_start(i).0;
            if item.table.is_some() && self.parts[i].item == old.parts[part].item {
                let source = &old.parts[part].source;
                let next = &self.parts[i].source;
                let line = source.line_number(row);
                let relative = row as isize - source.first_row(line) as isize;
                if let Some(mapped) = next.first_row(line).checked_add_signed(relative)
                    && mapped < next.rows()
                    && next.line_number(mapped) == line
                    && source
                        .mapped_cells(row)
                        .is_some_and(|cells| cells.is_empty())
                    && next
                        .mapped_cells(mapped)
                        .is_some_and(|cells| cells.is_empty())
                {
                    return Some(self.start(base + mapped));
                }
            }
            let above = old.parts[part].source.first_row(0).saturating_sub(row);
            if above > 0 {
                let first = self.parts[i].source.first_row(0);
                return Some(self.start(base + first.saturating_sub(above)));
            }
            let remaining = old.parts[part].rows.len() - row;
            if remaining <= item.trailing_rows().min(self.parts[i].item.trailing_rows()) {
                return Some(self.start(base + self.parts[i].rows.len() - remaining));
            }
        }
        if let (part, row) = old.row(point.row)
            && let Some(strip) = row.row_index
        {
            let strip = point.strip.unwrap_or(strip);
            let mut restored = self.locate(
                &part.item.id,
                &part.item.lines[row.line].id,
                point.byte,
                strip - 1,
            )?;
            restored.strip = Some(strip);
            return Some(restored);
        }
        self.restore(old, point)
    }
    /// Whether a row only separates or pads items.
    fn filler(&self, row: usize) -> bool {
        let (i, start, _) = self.source.segment(row);
        let part = &self.parts[i];
        let below = part.item.trailing_rows();
        !(part.source.first_row(0)..part.rows.len() - below).contains(&(row - start))
    }
    pub(super) fn cursor_rows(&self, row: usize) -> std::ops::Range<usize> {
        let (i, start, _) = self.source.segment(row);
        let part = &self.parts[i];
        let content = part.content();
        let above = if row == start + content.start {
            part.item.above.len()
        } else {
            0
        };
        let below = if row + 1 == start + content.end {
            part.item.below.len()
        } else {
            0
        };
        row - above..row + 1 + below
    }
    fn virtual_owner(&self, row: usize) -> Option<usize> {
        let (i, start, _) = self.source.segment(row);
        self.parts[i]
            .virtual_line(row - start)
            .map(|(_, owner)| start + owner)
    }
    fn first(&self, id: &str) -> Option<Point> {
        let i = *self.ids.get(id)?;
        Some(self.start(self.source.segment_start(i).0 + self.parts[i].source.first_row(0)))
    }
    /// The top row to use when the line of the old one is gone. A closed fold
    /// leaves its header there, and a removed line leaves the one below it.
    fn below(&self, old: &Self, point: &Point) -> Option<Point> {
        if let Some(id) = self.hidden.get(&old.row(point.row).0.item.id) {
            return self.first(id);
        }
        self.origin(old, point)
            .filter(|(_, gap)| *gap != Some("after"))
            .map(|(p, _)| p)
    }
    /// Move the top row, stopping next to a deferred range so that its pages can
    /// load before the reader crosses them.
    fn scroll(&self, from: usize, delta: isize) -> usize {
        let to = from
            .saturating_add_signed(delta)
            .min(self.source.rows() - 1);
        let (first, last) = (from.min(to), from.max(to));
        let (first, last) = (self.source.segment(first).0, self.source.segment(last).0);
        let near = self.source.segment(from).0;
        let mut parts = (first..=last).filter(|&i| i != near && self.parts[i].item.deferred > 0);
        if to < from {
            parts
                .next_back()
                .map_or(to, |i| self.source.segment_start(i + 1).0)
        } else {
            parts
                .next()
                .map_or(to, |i| self.source.segment_start(i).0 - 1)
        }
    }
    fn folded(&self, id: &str) -> Option<bool> {
        Some(self.parts[*self.ids.get(id)?].folded)
    }
    /// The row after an item and its descendants, or a row at least `limit`
    /// rows past its header.
    fn end(&self, id: &str, limit: usize) -> Option<usize> {
        let i = *self.ids.get(id)?;
        let header = self.first(id)?.row;
        let mut end = self.source.segment_start(i).0 + self.parts[i].rows.len();
        let mut family = HashSet::from([id]);
        for part in &self.parts[i + 1..] {
            let parent = part.item.parent.as_deref();
            if end >= header + limit || !parent.is_some_and(|id| family.contains(id)) {
                break;
            }
            family.insert(&part.item.id);
            end += part.rows.len();
        }
        Some(end)
    }
}

#[derive(Default, Clone)]
pub(super) struct Motion {
    pub cursor: Option<Point>,
    pub anchor: Option<Point>,
    pub(super) shape: Option<Shape>,
    pub find: Option<(char, char)>,
    pub goal: Option<(bool, usize)>,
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
        })
    }
}

#[derive(Clone)]
pub(super) struct Highlight {
    pattern: Pattern,
    style: Rc<str>,
    current: Rc<str>,
    keep: bool,
}
impl Highlight {
    fn read(t: &Table) -> Result<Self> {
        let style = t
            .get::<Option<String>>("style")?
            .unwrap_or_else(|| "search".into());
        Ok(Self {
            pattern: pattern(&t.get::<String>("query")?, t)?,
            current: format!("{style}.current").into(),
            style: style.into(),
            keep: t.get("keep")?,
        })
    }
    /// The match under the cursor comes last so that it paints over the rest.
    pub fn columns(
        &self,
        doc: &Document,
        row: usize,
        at: usize,
    ) -> Vec<(std::ops::Range<usize>, Rc<str>)> {
        let mut all = doc.matched_columns(row, &self.pattern, at);
        all.sort_by_key(|m| m.1);
        all.into_iter()
            .map(|(cols, on)| {
                (
                    cols,
                    Rc::clone(if on { &self.current } else { &self.style }),
                )
            })
            .collect()
    }
}

fn pattern(query: &str, opts: &Table) -> Result<Pattern> {
    if query.is_empty() || query.contains(['\n', '\r']) {
        return Err(Error::runtime("expected a nonempty query on one line"));
    }
    let fold = match opts.get::<Option<String>>("case")?.as_deref() {
        None | Some("smart") => !query.chars().any(char::is_uppercase),
        Some("ignore") => true,
        Some("match") => false,
        Some(_) => return Err(Error::runtime("expected smart, ignore or match case")),
    };
    Ok(Pattern::new(query, fold))
}

/// What a reader shows. Positions refer to `layout`.
#[derive(Clone)]
pub(super) struct Saved {
    layout: Rc<Layout>,
    state: Motion,
    top: Option<Point>,
    scrolled: bool,
    follow: bool,
    folds: Rc<HashMap<String, bool>>,
    loose: bool,
    highlight: Option<Highlight>,
}
impl UserData for Saved {}
impl Saved {
    fn onto(&self, layout: &Rc<Layout>) -> Self {
        let place = |p: &Option<Point>| layout.restore(&self.layout, p.as_ref()?);
        let mut state = self.state.clone();
        state.cursor = place(&self.state.cursor);
        state.anchor = place(&self.state.anchor);
        let lost = state.cursor.is_none();
        if let (Some(c), Some(a), Some(x), Some(y)) = (
            &state.cursor,
            &state.anchor,
            &self.state.cursor,
            &self.state.anchor,
        ) && !layout.keeps(&self.layout, [c, a], [x, y])
        {
            state.anchor = None;
        }
        if lost || state.anchor.is_none() {
            state.anchor = None;
            state.shape = None;
        }
        if lost && let Some(p) = &self.state.cursor {
            let folded = layout.hidden.get(&self.layout.row(p.row).0.item.id);
            state.cursor = folded
                .and_then(|id| layout.first(id))
                .or_else(|| Some(layout.origin(&self.layout, p)?.0));
        }
        Self {
            layout: Rc::clone(layout),
            state,
            top: self
                .top
                .as_ref()
                .and_then(|p| layout.restore_top(&self.layout, p)),
            scrolled: self.scrolled,
            follow: self.follow,
            folds: Rc::clone(&self.folds),
            loose: self.loose,
            highlight: self.highlight.clone(),
        }
    }
}

#[derive(Default)]
pub(super) struct Pending {
    motion: Option<Motion>,
    saved: Option<Saved>,
    highlight: Option<Option<Highlight>>,
    center: bool,
    reveal: Option<Point>,
    reveal_line: bool,
    folds: HashMap<String, bool>,
    follow: Option<bool>,
    rest: Option<Point>,
    destination: Option<(String, Option<String>, usize)>,
    /// The selection reaches the destination.
    extend: bool,
}

pub(super) struct Reader {
    explicit: bool,
    pub(super) layout: Rc<Layout>,
    pub(super) state: Motion,
    pub(super) top: Option<Point>,
    pub(super) height: usize,
    scrolled: bool,
    follow: bool,
    /// Scrolling or an opened fold paused follow, and the cursor has not moved
    /// since. Reaching the end in any way resumes it.
    loose: bool,
    /// The cursor stays on its line while the end scrolls by.
    rest: bool,
    initial: Option<bool>,
    folds: Rc<HashMap<String, bool>>,
    navigation: Option<Table>,
    pending: Pending,
    moved: bool,
    pub(super) highlight: Option<Highlight>,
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
    /// Whether the mount starts at the end and resumes following there.
    pub(super) fn tails(&self) -> bool {
        self.initial == Some(true)
    }
    /// Whether matches stay marked until the next motion.
    pub(super) fn searching(&self) -> bool {
        self.highlight.as_ref().is_some_and(|h| !h.keep)
    }
    pub(super) fn selection(&self, at: usize) -> Option<Selection> {
        Some(self.layout.source.visual(
            self.anchor()?,
            at,
            self.state.shape.unwrap_or(Shape::Character),
        ))
    }
    /// Virtual lines belong to their source row. For gaps and padding, pick the
    /// closest visible cursor stop, preferring the same item on a tie.
    fn settle(&self, row: usize) -> usize {
        let l = &*self.layout;
        if let Some(owner) = l.virtual_owner(row) {
            return owner;
        }
        if !l.filler(row) {
            return row;
        }
        let top = self.top.as_ref().map_or(0, |p| p.row);
        let shown = top..(top + self.height).min(l.source.rows());
        let rows = if shown.contains(&row) {
            shown
        } else {
            0..l.source.rows()
        };
        let (i, start, _) = l.source.segment(row);
        let below = row - start < l.parts[i].source.first_row(0);
        (1..rows.len())
            .flat_map(|n| {
                let (up, down) = (row.checked_sub(n), row.checked_add(n));
                if below { [down, up] } else { [up, down] }
            })
            .flatten()
            .find(|at| rows.contains(at) && l.holds(*at))
            .unwrap_or(row)
    }
    /// Whether going down to the end follows from there. A cursor that rests
    /// above the end of a followed document keeps following when it arrives.
    pub(super) fn resumes(&self) -> bool {
        self.initial == Some(true) && (!self.follow || self.rest) && self.state.anchor.is_none()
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
        let prior = old.map(|o| &o.layout);
        let pending = old.map(|r| &r.pending);
        let saved = pending.and_then(|p| p.saved.as_ref());
        let mut changed = reset || transfer;
        let mut folds = if reset {
            Rc::default()
        } else if let Some(s) = saved {
            changed |= old.is_some_and(|r| r.folds != s.folds);
            Rc::clone(&s.folds)
        } else {
            old.map(|r| Rc::clone(&r.folds)).unwrap_or_default()
        };
        let mut apply_fold = |k: String, v: bool| {
            let unchanged = prior.is_some_and(|l| {
                l.ids
                    .get(k.as_str())
                    .is_some_and(|&i| !l.parts[i].foldable || l.parts[i].folded == v)
            });
            if !unchanged {
                changed = true;
            }
            if folds.get(&k) != Some(&v) {
                Rc::make_mut(&mut folds).insert(k, v);
            }
        };
        if !reset
            && let Some(p) = pending
            && !p.folds.is_empty()
        {
            for (k, &v) in &p.folds {
                apply_fold(k.clone(), v);
            }
        }
        if let Some(j) = jump
            && let Some(map) = j.get::<Option<Table>>("folds")?
        {
            for pair in map.pairs::<String, Value>() {
                let (k, Value::Boolean(v)) = pair? else {
                    return Err(Error::runtime("expected a fold state"));
                };
                apply_fold(k, v);
            }
        }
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
            .or_else(|| saved.map(|s| &s.state))
            .or_else(|| old.map(|r| &r.state))
            .cloned()
            .unwrap_or_default();
        let mut moved = motion.is_some();
        let mut down = false;
        let explicit = pending.and_then(|p| p.highlight.as_ref());
        if motion.is_none()
            && saved.is_none()
            && let Some(l) = prior
            && let Some(row) = cursor.and_then(|id| l.index(id))
        {
            if state.cursor.as_ref().map(|p| p.row) != Some(row) {
                let row = old.map_or(row, |r| r.settle(row));
                down = state.cursor.as_ref().is_some_and(|p| p.row < row);
                state.cursor = Some(l.start(row));
                moved = true
            }
            if state.anchor.as_ref().map(|p| l.key(p.row)) != anchor {
                state.anchor = anchor.and_then(|id| l.index(id)).map(|i| l.start(i));
                moved = true
            }
        }
        let destination = pending.and_then(|p| p.destination.as_ref()).and_then(
            |(item, line, byte)| match line {
                Some(line) => layout.locate(item, line, *byte, 0),
                None => layout.first(item),
            },
        );
        moved |= destination.is_some();
        let extend = destination.is_some() && pending.is_some_and(|p| p.extend);
        let mut target = destination.or(jump
            .map(|j| j.get::<Option<String>>("item"))
            .transpose()?
            .flatten()
            .and_then(|id| layout.first(&id)));
        if target.is_none()
            && let Some(id) = opts.get::<Option<String>>("home")?
        {
            target = layout.first(&id)
        }
        let top_offset = jump
            .map(|j| j.get::<Option<usize>>("top_offset"))
            .transpose()?
            .flatten();
        if let (Some(at), Some(offset)) = (&target, top_offset) {
            let (segment, base, _) = layout.source.segment(at.row);
            let source = &layout.parts[segment].source;
            let end = source.lines() - 1;
            let limit = source
                .offset(source.first_row(end), source.text(end).len())
                .unwrap_or_default();
            let (row, byte) = source.position(offset.min(limit));
            target = Some(Point {
                row: base + row,
                byte,
                strip: None,
            });
        }
        let initial = opts.get::<Option<bool>>("follow")?;
        let resting = pending
            .and_then(|p| p.rest.as_ref())
            .filter(|p| motion.is_none_or(|m| m.cursor.as_ref() == Some(p)))
            .filter(|_| jump.is_none() && old.is_some_and(|r| r.follow));
        if let Some(p) = resting {
            state.cursor = Some(p.clone());
            moved = false;
        }
        let mut follow = old
            .filter(|r| r.initial == initial)
            .map_or(initial.unwrap_or(false), |r| {
                saved.map_or(r.follow, |s| s.follow)
            });
        let scrolled = saved
            .map(|s| s.scrolled)
            .or_else(|| old.map(|o| o.scrolled))
            .unwrap_or(false);
        let mut loose = saved.map_or_else(|| old.is_some_and(|r| r.loose), |s| s.loose);
        let mut rest = resting.is_some() || old.is_some_and(|r| r.rest);
        if moved || target.is_some() || pending.is_some_and(|p| p.reveal.is_some()) {
            follow = false;
            loose = false;
        }
        let asked = jump
            .map(|j| j.get::<Option<bool>>("follow"))
            .transpose()?
            .flatten();
        if let Some(v) = pending.and_then(|p| p.follow).or(asked) {
            follow = v;
            loose = false;
            rest = false;
        }
        let snap = asked == Some(true)
            || motion.is_none() && pending.is_some_and(|p| p.follow == Some(true));
        let mut toggled: Vec<String> =
            pending.map_or_else(Vec::new, |p| p.folds.keys().cloned().collect());
        if let Some(j) = jump.filter(|_| !transfer && top_offset.is_none())
            && let Some(map) = j.get::<Option<HashMap<String, bool>>>("folds")?
        {
            toggled.extend(map.into_keys());
        }
        let turned = |closed: bool, at: &Point| {
            let mut ids = toggled.iter().filter(|id| {
                prior.and_then(|l| l.folded(id)) == Some(!closed)
                    && layout.folded(id) == Some(closed)
            });
            let at = &*layout.row(at.row).0.item.id;
            let id = ids.clone().find(|id| *id == at);
            id.or_else(|| ids.next().filter(|_| ids.next().is_none()))
        };
        let count = layout.source.rows();
        let last = count.saturating_sub(height);
        let mut scrolling = wheel != 0;
        let mut top = None;
        let mut still = !moved;
        if count > 0 {
            let restore = |p: &Point| layout.restore(prior?, p);
            let mut previous = saved
                .map_or_else(|| old.and_then(|r| r.top.as_ref()), |s| s.top.as_ref())
                .and_then(|p| {
                    let top = layout.restore_top(prior?, p);
                    top.or_else(|| layout.below(prior?, p).filter(|_| !transfer))
                });
            let mut start = previous.as_ref().map_or(0, |p| p.row.min(last));
            let current = state.cursor.as_ref().and_then(|point| {
                if !moved
                    && old.is_some_and(|r| !r.explicit)
                    && state.anchor.is_none()
                    && prior?.row(point.row).1.row_index.is_none()
                {
                    layout.restore_top(prior?, point)
                } else {
                    restore(point)
                }
            });
            let held = current.clone();
            let mut mark = state.anchor.as_ref().and_then(restore);
            if let (Some(c), Some(a), Some(before), Some(x), Some(y)) =
                (&current, &mark, prior, &state.cursor, &state.anchor)
                && (changed || before.revision != layout.revision || before.filter != layout.filter)
                && !extend
                && !layout.keeps(before, [c, a], [x, y])
            {
                mark = None
            }
            let tail = || {
                let padding = layout.parts.last().map_or(0, |p| p.item.trailing_rows());
                layout.start(count - 1 - padding)
            };
            let targeted = target.is_some();
            if !extend && (current.is_none() || targeted) {
                mark = None;
            }
            let mut pos = target.or(current).unwrap_or_else(|| {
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
            });
            if let Some(owner) = layout.virtual_owner(pos.row) {
                pos = layout.start(owner);
            }
            let ended = layout.source.last_stop(pos.row, height);
            if initial == Some(true) && !follow && mark.is_none() && wheel == 0 && start == last {
                let shut = turned(true, &pos).is_some();
                if loose || (down || shut) && ended {
                    follow = true;
                    rest = shut;
                }
            }
            let opened = turned(false, &pos).and_then(|id| Some((id, layout.first(id)?)));
            if let Some((_, header)) = &opened
                && follow
                && !snap
            {
                if header.row < last {
                    follow = false;
                    loose = true;
                    if layout.row(pos.row).0.item.id != layout.row(header.row).0.item.id {
                        pos = header.clone();
                    }
                } else {
                    rest = true;
                }
            }
            if follow {
                mark = None;
                start = last;
                if snap || pos.row < last || !rest && !ended {
                    pos = tail();
                    rest = false;
                }
            } else if top_offset.is_some() {
                start = pos.row.min(last);
                previous = Some(pos.clone());
            } else if let Some((id, header)) = &opened
                && (header.row == pos.row || (start..start + height).contains(&header.row))
            {
                let end = layout.end(id, height).unwrap_or(0).min(header.row + height);
                start = start.max(end.saturating_sub(height)).min(header.row);
            }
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
            start = layout.scroll(start, wheel).min(last);
            if wheel > 0 && start == last && initial == Some(true) && mark.is_none() {
                follow = true;
                rest = false;
                pos = tail();
            } else if start != before_wheel {
                follow = false;
                loose = true;
            }
            if reveal.is_some() || mark.is_some() && (scrolling || !moved && scrolled) {
                scrolling = true
            } else if scrolling
                || (!moved
                    && !follow
                    && mark.is_none()
                    && !targeted
                    && old.is_some_and(|r| {
                        !r.explicit && (r.layout.width != width || r.layout.cell != cell)
                    }))
            {
                let rows = start..(start + height).min(count);
                if !rows.contains(&pos.row) {
                    let nearest = if pos.row < start {
                        rows.clone().find(|&row| layout.holds(row))
                    } else {
                        rows.clone().rfind(|&row| layout.holds(row))
                    };
                    pos = layout.start(nearest.unwrap_or(pos.row.clamp(start, rows.end - 1)));
                }
            } else {
                if pending.is_some_and(|p| p.center) && !(start..start + height).contains(&pos.row)
                {
                    start = pos.row.saturating_sub(height / 2).min(last);
                }
                if (moved || targeted) && pos.row < height && (0..pos.row).all(|r| !layout.holds(r))
                {
                    start = 0;
                }
                let band = layout.cursor_rows(pos.row);
                if band.len() > 1 {
                    start = show(start, band.start);
                    start = show(start, band.end - 1);
                }
                start = show(start, pos.row);
                if pending.is_some_and(|p| p.reveal_line)
                    && layout.row(pos.row).1.row_index.is_some()
                {
                    let next = layout.source.line_number(pos.row) + 1;
                    let end = if next < layout.source.lines() {
                        layout.source.first_row(next)
                    } else {
                        count
                    };
                    start = show(start, end.min(pos.row + height) - 1);
                }
            }
            top = Some(
                previous
                    .filter(|p| p.row == start)
                    .unwrap_or_else(|| layout.viewport_start(start)),
            );
            still &= held.as_ref() == Some(&pos);
            state.cursor = Some(pos);
            state.anchor = mark;
        } else {
            state.cursor = None;
            state.anchor = None
        }
        let highlight = explicit.cloned().unwrap_or_else(|| {
            saved
                .map_or_else(
                    || old.and_then(|r| r.highlight.as_ref()),
                    |s| s.highlight.as_ref(),
                )
                .filter(|h| h.keep || still)
                .cloned()
        });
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
            height,
            follow,
            loose: loose && !follow,
            rest: rest && follow,
            initial,
            explicit: !follow && (moved || wheel == 0 && old.is_some_and(|r| r.explicit)),
            scrolled: scrolling,
            folds,
            navigation,
            pending: Pending::default(),
            moved: motion.is_none() && moved,
            highlight,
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
        t.set("find", self.state.find.map(|(d, c)| format!("{d}{c}")))?;
        t.set("explicit", self.explicit)?;
        t.set("moved", self.moved)?;
        t.set("follow", self.follow)?;
        t.set("rows", self.layout.source.rows())?;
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
            .locate(&item, &line, byte, 0)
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
        if let Some(block) = &item.table {
            t.set("source_byte", block.source_byte(i, byte))?;
        }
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
                && r.pending.saved.is_none()
                && r.pending.folds.is_empty()
                && r.pending.follow.is_none())
        });
        m.add_method("settled", |_, r, ()| {
            Ok(r.pending.folds.is_empty() && r.pending.follow.is_none())
        });
        m.add_method_mut("commit", |_, r, t: Table| {
            if let Some(saved) = t.get::<Option<AnyUserData>>("saved")? {
                let mut saved = saved.borrow::<Saved>()?.onto(&r.layout);
                if saved.state.cursor.is_none() {
                    saved.state.cursor.clone_from(&r.state.cursor);
                }
                if saved.top.is_none() {
                    saved.top.clone_from(&r.top);
                }
                r.pending.saved = Some(saved);
                r.pending.motion = None;
                r.pending.highlight = None;
            }
            if let Some(m) = t.get::<Option<Table>>("motion")? {
                r.pending.reveal_line = m.get("reveal_line")?;
                r.pending.center = m.get("center")?;
                let mut motion = Motion::read(&m)?;
                if m.get("extend")? {
                    let from = r.pending.saved.as_ref().map_or(&r.state, |s| &s.state);
                    motion.anchor.clone_from(&from.anchor);
                    motion.shape = from.shape;
                }
                r.pending.motion = Some(motion)
            }
            if let Some(p) = t.get::<Option<Table>>("destination")? {
                r.pending.destination = Some((
                    p.get("item")?,
                    p.get("line")?,
                    p.get::<Option<usize>>("byte")?.unwrap_or_default(),
                ));
                r.pending.center = true;
                r.pending.extend = t.get("extend")?;
            }
            match t.get::<Value>("highlight")? {
                Value::Nil => {}
                Value::Table(h) => r.pending.highlight = Some(Some(Highlight::read(&h)?)),
                _ => r.pending.highlight = Some(None),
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
            if let Some(p) = t.get::<Option<Table>>("rest")? {
                let p = Point::read(p)?;
                let row = r.settle(p.row);
                r.pending.rest = Some(if row == p.row { p } else { r.layout.start(row) })
            }
            Ok(())
        });
        m.add_method("save", |_, r, ()| {
            Ok(Saved {
                layout: Rc::clone(&r.layout),
                state: r.state.clone(),
                top: r.top.clone(),
                scrolled: r.scrolled,
                follow: r.follow,
                folds: Rc::clone(&r.folds),
                loose: r.loose,
                highlight: r.highlight.clone(),
            })
        });
        m.add_method("saved_cursor", |lua, r, saved: AnyUserData| {
            let saved = saved.borrow::<Saved>()?;
            let cursor = saved.state.cursor.as_ref();
            let Some((p, gap)) = cursor.and_then(|p| r.layout.origin(&saved.layout, p)) else {
                return Ok((None, None));
            };
            Ok((Some(r.layout.point(lua, &p)?), gap))
        });
        m.add_method(
            "search",
            |lua, r, (query, opts, from): (String, Table, Option<Table>)| {
                let count = match opts.get::<Value>("count")? {
                    Value::Nil => 1,
                    Value::Integer(n @ 1..) => n as usize,
                    _ => return Err(Error::runtime("expected a positive count")),
                };
                let pattern = pattern(&query, &opts)?;
                let doc = &r.layout.source;
                let backward: bool = opts.get("backward")?;
                let start = if let Some(p) = from {
                    let (row, _, byte) = r.layout.address(&p)?;
                    let at = doc
                        .checked_offset(row, byte)
                        .ok_or_else(|| Error::runtime("invalid grapheme position"))?;
                    match p.get::<Option<String>>("gap")?.as_deref() {
                        None => at + usize::from(!backward),
                        Some("before") => doc.line_start(at),
                        Some("after") => doc.line_end(at) + 1,
                        Some(_) => return Err(Error::runtime("expected before or after")),
                    }
                } else if let Some(at) = r.cursor() {
                    at + usize::from(!backward)
                } else {
                    return Ok(None);
                };
                let wrap = opts.get::<Option<bool>>("wrap")?.unwrap_or(true);
                let Some((found, wrapped)) = doc
                    .find_from(start, &pattern, backward, count)
                    .filter(|m| wrap || !m.1)
                else {
                    return Ok(None);
                };
                let (row, byte) = doc.position(found.start);
                let t = r.layout.position(lua, doc.line_number(row), byte)?;
                t.set("end_byte", byte + found.len())?;
                t.set("wrapped", wrapped)?;
                Ok(Some(t))
            },
        );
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
        m.add_method("link", |lua, r, (key, column): (i64, usize)| {
            let Some(row) = r.layout.index(key) else {
                return Ok(None);
            };
            let (part, line) = r.layout.row(row);
            let actions = &part.item.lines[line.line].actions;
            let action = if actions.is_empty() {
                line.actions.iter().find(|a| a.range.contains(&column))
            } else if let Some(x) = column.checked_sub(line.indent) {
                r.layout
                    .source
                    .cells(row)
                    .into_iter()
                    .find(|(cols, _)| cols.contains(&x))
                    .and_then(|(_, bytes)| {
                        let j = actions.partition_point(|a| a.range.end <= bytes.start);
                        actions.get(j).filter(|a| a.range.contains(&bytes.start))
                    })
            } else {
                None
            };
            action
                .map(|a| lua.create_string(a.value.as_bytes()))
                .transpose()
        });
        m.add_method("link_at", |lua, r, pos: Table| {
            let (row, _, byte) = r.layout.address(&pos)?;
            let (part, line) = r.layout.row(row);
            let source_line = &part.item.lines[line.line];
            let actions = &source_line.actions;
            let action = if !actions.is_empty() {
                let j = actions.partition_point(|a| a.range.end <= byte);
                actions.get(j).filter(|a| a.range.contains(&byte))
            } else if source_line.media.is_some() {
                line.actions.first()
            } else {
                r.layout
                    .source
                    .cells(row)
                    .into_iter()
                    .find(|(_, bytes)| bytes.start == byte || bytes.contains(&byte))
                    .and_then(|(cols, _)| {
                        line.actions.iter().find(|a| a.range.contains(&cols.start))
                    })
            };
            action
                .map(|a| lua.create_string(a.value.as_bytes()))
                .transpose()
        });
        m.add_method("line_text", |lua, r, pos: Table| {
            let (_, n, _) = r.layout.address(&pos)?;
            let text = r.layout.source.text(n);
            if text.len() > 65536 {
                return Err(Error::runtime("line exceeds 64 KiB"));
            }
            lua.create_string(text.as_bytes())
        });
        m.add_method("row", |lua, r, i: usize| r.row_table(lua, i));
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
            t.set(
                "text",
                item.lines[i].media.as_ref().map_or(text, |m| &*m.alt),
            )?;
            Ok(Some(t))
        });
        m.add_method(
            "covers",
            |_, r, (old, a, z): (AnyUserData, Table, Table)| {
                r.layout.covers(&old.borrow::<Self>()?.layout, &a, &z)
            },
        );
        m.add_method("locate", |_, r, p: Table| Ok(r.layout.address(&p)?.0 + 1));
        m.add_method("row_of", |_, r, p: Table| {
            let (item, line) = (p.get::<String>("item")?, p.get::<String>("line")?);
            Ok(r.layout
                .locate(&item, &line, p.get("byte")?, 0)
                .map(|p| p.row + 1))
        });
        m.add_method("check_highlight", |_, _, (query, opts): (String, Table)| {
            pattern(&query, &opts).map(|_| ())
        });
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
        let filler = self.layout.filler(row) && self.layout.virtual_owner(row).is_none();
        t.set("filler", filler)?;
        if part.item.table.is_some() {
            t.set("mapped", true)?;
        }
        if let [s] = part.item.lines[r.line].spans.as_slice() {
            t.set("style", s.style.as_str())?
        }
        Ok(Some(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_slots_remeasure_prepared_rows_for_each_reader() -> Result<()> {
        let lua = Lua::new();
        let lent = lua.create_table()?;
        super::super::stream::install(&lua, &lent)?;
        let data = lua.create_userdata(Store::default())?;
        lua.load(r#"
            local api,store = ...
            local md = "π\n\n| a | b |\n|---|---|\n| ![Antes](x) | ![Ahora](y) |"
            local specs = {
                {id="left",offset=md:find("x)",1,true)+1,width_px=100,height_px=100,max_columns=8,action="first"},
                {id=2,offset=#md-2,width_px=100,height_px=100,max_columns=8,action="second"}
            }
            local ops = api.markdown_blocks(md,{prefix="t",width=60,media=specs})
            local item = ops.inserted[2].item
            assert(item.kind=="table" and item.start_byte==4 and item.end_byte==#md)
            assert(ops.inserted[1].item.kind=="paragraph")
            store:replace {item}
        "#).call::<()>((lent,data.clone()))?;
        let mount = |prior: Option<&Reader>, h: usize| {
            let opts: Table = lua
                .load("return {width=60,height=30,cell={width=8,height=...}}")
                .call(h)?;
            Reader::mount(&*data.borrow::<Store>()?, prior, opts, 1)
        };
        let first = mount(None, 16)?;
        let second = mount(Some(&first), 8)?;
        for (r, height) in [(&first, 4), (&second, 8)] {
            assert_eq!(r.layout.source.text(1), "Antes\tAhora");
            let row = r.layout.parts[0]
                .rows
                .iter()
                .position(|r| !r.media.is_empty())
                .unwrap();
            let point = r.layout.point(&lua, &r.layout.start(row + height - 1))?;
            let slots: Vec<Table> = point.get("media")?;
            assert_eq!(slots[0].get::<String>("id")?, "left");
            assert_eq!(slots[1].get::<i64>("id")?, 2);
            for slot in slots {
                assert_eq!(slot.get::<usize>("height")?, height);
                assert_eq!(slot.get::<usize>("row")?, height);
            }
            assert!(r.layout.row(row + height).1.media.is_empty());
        }
        Ok(())
    }

    #[test]
    fn table_layout_survives_sibling_updates_and_tracks_raw_bytes() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        let update:Function=lua.load(r#"
            return function(store,title,cell)
                store:replace {
                    {id="title",lines={{id="title",text=title}}},
                    {id="report",markdown_table="\n| A | B |\n| -- | -- |\n| &amp; | ["..cell.."](https://example.test) |"}
                }
            end
        "#).eval()?;
        let mount = |old: Option<&Reader>, width: usize, title: &str, cell: &str| {
            update.call::<()>((data.clone(), title, cell))?;
            let opts = lua.create_table()?;
            opts.set("width", width)?;
            opts.set("height", 20)?;
            Reader::mount(&*data.borrow::<Store>()?, old, opts, 1)
        };
        let first = mount(None, 90, "before", "界")?;
        let same = mount(Some(&first), 90, "after", "界")?;
        let narrow = mount(Some(&same), 14, "after", "界")?;
        let changed = mount(Some(&narrow), 14, "after", "other")?;
        let parts = [&first, &same, &narrow, &changed].map(|r| &r.layout.parts[1]);
        assert!(Rc::ptr_eq(parts[0], parts[1]));
        assert!(!Rc::ptr_eq(parts[1], parts[2]));
        assert!(!Rc::ptr_eq(parts[2], parts[3]));
        for r in [&first, &same, &narrow] {
            assert_eq!(r.layout.source.text(2), "&\t界");
            let p = r.layout.locate("report", "2", 2, 0).unwrap();
            let raw = r.layout.point(&lua, &p)?.get::<usize>("source_byte")?;
            let md = &r.layout.parts[1].item.table.as_ref().unwrap().markdown;
            assert_eq!(raw, md.find('界').unwrap());
            assert!(
                r.layout
                    .source
                    .cells(p.row)
                    .iter()
                    .any(|(_, b)| *b == (2..5))
            );
        }
        Ok(())
    }

    #[test]
    fn markdown_previews_preserve_line_ids_cursor_and_viewport() -> Result<()> {
        let lua = Lua::new();
        let api = lua.create_table()?;
        super::super::stream::install(&lua, &api)?;
        let data = lua.create_userdata(Store::default())?;
        let publish = lua
            .load(
                r#"
                local api, store, first, show = ...
                local media = {{id="pic",url="x",width_px=20,height_px=20,max_rows=3}}
                local opts = {prefix="m",width=60,media=show and media or nil}
                local ops = api.markdown_blocks(first.."\n- target\n- after\n- last",opts)
                store:replace {ops.inserted[1].item}
                "#,
            )
            .into_function()?;
        for (first, target, added) in [
            ("- caption ![pic](x)", 2, 1),
            ("- ![pic](x)", 2, 0),
            ("- ![](x)", 2, 0),
            ("- caption\n  ![](x)", 2, 1),
            ("- caption\n  ![](x)\n  ![](x)", 2, 2),
            ("- caption\n  ![](y)\n  ![pic](x)", 4, 0),
            ("- [Watch](x)", 2, 1),
            ("- caption ![pic](x) ![pic](x)", 2, 2),
        ] {
            let mount = |prior: Option<&Reader>, show| {
                publish.call::<()>((&api, &data, first, show))?;
                let opts = lua.create_table()?;
                opts.set("width", 60)?;
                opts.set("height", 2)?;
                opts.set("wheel", if prior.is_none() { target - 1 } else { 0 })?;
                Reader::mount(&*data.borrow::<Store>()?, prior, opts, 1)
            };
            let mut before = mount(None, false)?;
            before.state.cursor = Some(Point {
                byte: 4,
                ..before.layout.start(target - 1)
            });
            let loaded = mount(Some(&before), true)?;
            let removed = mount(Some(&loaded), false)?;
            for (reader, extra) in [(&before, 0), (&loaded, added), (&removed, 0)] {
                let lines = &reader.layout.parts[0].item.lines;
                let index = target - 1 + extra;
                assert_eq!(lines[index].text, "- target", "{first}");
                assert_eq!(lines[index].id, target.to_string(), "{first}");
                assert_eq!(lines[index + 1].id, (target + 1).to_string());
                let ids: HashSet<_> = lines.iter().map(|l| &l.id).collect();
                assert_eq!(ids.len(), lines.len());
                for row in [cursor(reader), top(reader)] {
                    assert_eq!(reader.layout.row(row).1.text, "• target", "{first}");
                }
                assert_eq!(reader.state.cursor.as_ref().unwrap().byte, 4);
            }
        }
        Ok(())
    }

    #[test]
    fn mixed_lines_publish_exact_slots_and_keep_decorations() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store = ...
            store:replace {{ id="doc",lines={
                {id="intro",text="Intro"},
                {id="image",prefix={text="• "},continuation={text="▎ "},
                  media={id="pic",column=2,width_px=2,height_px=1,max_rows=3,action="open"}},
                {id="after",text="After"},
            }}}
        "#,
        )
        .call::<()>(data.clone())?;
        let opts: Table = lua.load("return {width=14,height=12}").eval()?;
        let r = Reader::mount(&*data.borrow::<Store>()?, None, opts, 1)?;
        for i in 0..5 {
            let pos = r.layout.point(&lua, &r.layout.start(i))?;
            if i == 0 || i == 4 {
                assert!(!pos.contains_key("media")?);
                continue;
            }
            let row = r.layout.row(i).1;
            assert_eq!(row.spans[0].text, if i == 1 { "• " } else { "▎ " });
            assert_eq!(row.actions[0].range, 2..14);
            lua.load(
                r#"
                local p,i=...
                local slot = p.media[1]
                assert(#p.media==1 and slot.id=="pic" and slot.column==2)
                assert(slot.row==i and p.row_index==i and slot.width==12 and slot.height==3)
                assert(not slot.max_columns and not slot.max_rows)
            "#,
            )
            .call::<()>((pos, i))?;
        }
        Ok(())
    }

    #[test]
    fn mixed_item_keeps_text_and_strip_anchors_per_reader() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store = ...
            store:replace { {id="turn",lines={
                {id="before",text="Before"},
                {id="image",media={width_px=2,height_px=1,max_rows=10,alt="Café 界"}},
                {id="after",text="After 界"},
                {id="end",text="End"},
            }} }
        "#,
        )
        .call::<()>(data.clone())?;
        let store = data.borrow::<Store>()?;
        let mount = |old: Option<&Reader>, width: usize, cell: Option<(u16, u16)>, wheel: i32| {
            let opts = lua.create_table()?;
            opts.set("width", width)?;
            opts.set("height", 2)?;
            opts.set("wheel", wheel)?;
            if let Some((w, h)) = cell {
                let pixels = lua.create_table()?;
                pixels.set("width", w)?;
                pixels.set("height", h)?;
                opts.set("cell", pixels)?;
            }
            Reader::mount(&store, old, opts, 1)
        };
        layout::WRAPS.with_borrow_mut(|w| w.clear());
        let mut left = mount(None, 40, Some((9, 18)), 11)?;
        let right = mount(None, 32, Some((10, 24)), 4)?;
        assert_eq!(left.layout.source.rows(), 13);
        assert_eq!(right.layout.source.rows(), 10);
        let right = mount(Some(&right), 32, Some((10, 24)), 0)?;
        assert_eq!(right.top.as_ref().unwrap().row, 4);
        assert_eq!(right.layout.row(4).1.row_index, Some(4));
        left.state.anchor = left.state.cursor.clone();
        left.state.cursor.as_mut().unwrap().byte = 2;
        for (cell, top) in [(Some((10, 24)), 9), (None, 11)] {
            left = mount(Some(&left), 40, cell, 0)?;
            assert_eq!(left.top.as_ref().unwrap().row, top);
            let doc = &left.layout.source;
            let selection = left.selection(left.cursor().unwrap()).unwrap();
            assert_eq!(doc.copy(&selection), "Aft");
            assert_eq!(
                doc.copy(&doc.visual(0, doc.size(), Shape::Line)),
                "Before\nCafé 界\nAfter 界\nEnd"
            );
            assert_eq!(right.top.as_ref().unwrap().row, 4);
        }
        layout::WRAPS.with_borrow(|w| assert_eq!(w.iter().map(|v| v.2).sum::<usize>(), 6));
        Ok(())
    }

    fn log(lua: &Lua, body: usize) -> Result<AnyUserData> {
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store, body = ...
            local function item(id, parent, folded)
                return {id=id,parent=parent,foldable=folded,folded=folded,lines={{id="1",text=id.." text"}}}
            end
            local items = {}
            for i=1,30 do items[i]=item("row"..i) end
            items[31]=item("tool",nil,true)
            for i=1,body do items[31+i]=item("body"..i,"tool") end
            store:replace(items)
        "#,
        )
        .call::<()>((data.clone(), body))?;
        Ok(data)
    }

    fn remount(
        lua: &Lua,
        data: &AnyUserData,
        old: Option<&Reader>,
        follow: bool,
        set: impl FnOnce(&Table) -> Result<()>,
    ) -> Result<Reader> {
        let opts = lua.create_table()?;
        opts.set("width", 20)?;
        opts.set("height", 10)?;
        opts.set("follow", follow)?;
        set(&opts)?;
        Reader::mount(&*data.borrow::<Store>()?, old, opts, 1)
    }

    fn fold(r: &mut Reader, closed: bool) {
        r.pending.folds.insert("tool".into(), closed);
    }

    fn top(r: &Reader) -> usize {
        r.top.as_ref().unwrap().row
    }

    fn cursor(r: &Reader) -> usize {
        r.state.cursor.as_ref().unwrap().row
    }

    #[test]
    fn virtual_lines_follow_the_cursor_and_leave_padding_and_gaps_inactive() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store = ...
            store:replace {
                {id="a", lines={{id="1", text="First"}}},
                {id="b", gap=1, virt_lines={below={{{text="Details"}}, {{text="More"}}}}, padding_bottom=1, lines={{id="1", text="Second"}}},
            }
            "#,
        )
        .call::<()>(data.clone())?;
        for (height, expected) in [(4, 1), (3, 2), (2, 2), (1, 2)] {
            let r = remount(&lua, &data, None, false, |opts| {
                opts.set("height", height)?;
                opts.set("home", "b")
            })?;
            assert_eq!((top(&r), cursor(&r)), (expected, 2));
            let filler = |i| r.row_table(&lua, i)?.unwrap().get::<bool>("filler");
            assert!(filler(2)?);
            assert!(!filler(4)?);
            assert!(!filler(5)?);
            assert!(filler(6)?);
            assert_eq!(r.settle(4), 2);
            assert!(!r.layout.holds(3));
            assert_eq!(r.layout.source.lines(), 2);
        }
        lua.load(
            r#"
            local store = ...
            store:replace {
                {id="a", virt_lines={above={{{text="Details"}}, {{text="More"}}}}, lines={{id="1", text="First"}}},
            }
            "#,
        )
        .call::<()>(data.clone())?;
        for (height, expected) in [(3, 0), (2, 1), (1, 2)] {
            let r = remount(&lua, &data, None, false, |opts| opts.set("height", height))?;
            assert_eq!((top(&r), cursor(&r)), (expected, 2));
            assert_eq!(r.settle(0), 2);
        }
        lua.load(
            r#"
            local store = ...
            store:replace {
                { id="a", lines={{id="1", text="Title"}}, padding_top=1, padding_bottom=1,
                  virt_lines={above={{{text="Before"}}}, below={{{text="After"}}}} },
                { id="b", lines={{id="1", text="One"},{id="2", text="Two"}},
                  virt_lines={above={{{text="Before"}}}, below={{{text="After"}}}} },
            }
        "#,
        )
        .call::<()>(data.clone())?;
        let r = remount(&lua, &data, None, false, |opts| opts.set("height", 10))?;
        assert_eq!(r.layout.cursor_rows(2), 1..4);
        assert_eq!((r.settle(1), r.settle(3)), (2, 2));
        assert_eq!(r.layout.cursor_rows(6), 5..7);
        assert_eq!(r.layout.cursor_rows(7), 7..9);
        assert_eq!((r.settle(5), r.settle(8)), (6, 7));
        assert_eq!(r.layout.source.lines(), 3);
        Ok(())
    }

    #[test]
    fn opening_a_fold_reveals_its_body_and_keeps_the_header() -> Result<()> {
        let lua = Lua::new();
        for follow in [true, false] {
            for (body, shown, chases) in [
                (5, 26, true),
                (9, 30, true),
                (10, 30, false),
                (40, 30, false),
            ] {
                let data = log(&lua, body)?;
                let mount = |old: Option<&Reader>| remount(&lua, &data, old, follow, |_| Ok(()));
                let mut r = mount(None)?;
                r.state.cursor = Some(r.layout.start(30));
                r.top = Some(r.layout.start(21));
                fold(&mut r, false);
                let mut r = mount(Some(&r))?;
                assert_eq!((top(&r), cursor(&r)), (shown, 30), "{body} {follow}");
                assert_eq!(r.follow, follow && chases, "{body}");
                fold(&mut r, true);
                let r = mount(Some(&r))?;
                assert_eq!((top(&r), cursor(&r), r.follow), (21, 30, follow), "{body}");
            }
        }
        Ok(())
    }

    #[test]
    fn navigating_to_a_fold_reveals_its_body() -> Result<()> {
        let lua = Lua::new();
        for (body, shown) in [(5, 26), (40, 30)] {
            let data = log(&lua, body)?;
            let mut r = remount(&lua, &data, None, false, |_| Ok(()))?;
            r.state.cursor = Some(r.layout.start(30));
            r.top = Some(r.layout.start(21));
            let jump: Table = lua.load("return {item='tool',folds={tool=false}}").eval()?;
            let r = remount(&lua, &data, Some(&r), false, |o| o.set("navigate", jump))?;
            assert_eq!((top(&r), cursor(&r)), (shown, 30), "{body}");
        }
        Ok(())
    }

    #[test]
    fn opening_a_fold_leaves_an_explicit_cursor_and_distant_headers_alone() -> Result<()> {
        let lua = Lua::new();
        let data = log(&lua, 40)?;
        let mount = |old: Option<&Reader>| remount(&lua, &data, old, false, |_| Ok(()));
        let mut r = mount(None)?;
        fold(&mut r, false);
        let r = mount(Some(&r))?;
        assert_eq!((top(&r), cursor(&r)), (0, 0));
        let mut r = mount(None)?;
        r.state.cursor = Some(r.layout.start(24));
        r.top = Some(r.layout.start(21));
        fold(&mut r, false);
        let r = mount(Some(&r))?;
        assert_eq!((top(&r), cursor(&r)), (24, 24));
        Ok(())
    }

    #[test]
    fn closing_a_fold_from_inside_shows_its_header() -> Result<()> {
        let lua = Lua::new();
        let data = log(&lua, 40)?;
        let mount = |old: Option<&Reader>| remount(&lua, &data, old, false, |_| Ok(()));
        let mut r = mount(None)?;
        fold(&mut r, false);
        let mut r = mount(Some(&r))?;
        r.state.cursor = Some(r.layout.start(55));
        r.top = Some(r.layout.start(50));
        fold(&mut r, true);
        let r = mount(Some(&r))?;
        assert_eq!((top(&r), cursor(&r)), (21, 30));
        Ok(())
    }

    #[test]
    fn geometry_resumes_follow_after_the_wheel_but_not_after_a_motion_or_a_request() -> Result<()> {
        let lua = Lua::new();
        let data = log(&lua, 0)?;
        let mount = |old: Option<&Reader>, height: usize, wheel: i32| {
            remount(&lua, &data, old, true, |o| {
                o.set("height", height)?;
                o.set("wheel", wheel)
            })
        };
        let r = mount(None, 10, 0)?;
        let r = mount(Some(&r), 10, -3)?;
        assert_eq!((top(&r), r.follow), (18, false));
        let r = mount(Some(&r), 12, 0)?;
        assert_eq!((top(&r), r.follow), (18, false));
        let mut r = mount(Some(&r), 13, 0)?;
        assert_eq!((top(&r), cursor(&r), r.follow), (18, 30, true));

        r.pending.motion = Some(Motion {
            cursor: Some(r.layout.start(29)),
            ..Motion::default()
        });
        let r = mount(Some(&r), 13, 0)?;
        assert!(!mount(Some(&r), 40, 0)?.follow);
        let mut r = mount(None, 10, 0)?;
        r.pending.follow = Some(false);
        let r = mount(Some(&r), 10, 0)?;
        assert!(!mount(Some(&r), 40, 0)?.follow);
        Ok(())
    }

    #[test]
    fn a_resting_cursor_stays_until_the_end_scrolls_past_it() -> Result<()> {
        let lua = Lua::new();
        let data = log(&lua, 0)?;
        let mount = |old: Option<&Reader>| remount(&lua, &data, old, true, |_| Ok(()));
        let mut r = mount(None)?;
        r.pending.rest = Some(r.layout.start(24));
        let mut r = mount(Some(&r))?;
        for (extra, at) in [(0, 24), (3, 24), (1, 34)] {
            let revision = data.borrow::<Store>()?.revision;
            lua.load(
                r#"
                local store, n, extra, revision = ...
                local items = {}
                for i=1,extra do items[i]={item={id="new"..n.."/"..i,lines={{id="1",text="new"}}}} end
                if extra > 0 then store:patch(revision, {inserted=items}) end
            "#,
            )
            .call::<()>((data.clone(), at, extra, revision))?;
            r = mount(Some(&r))?;
            assert!(r.follow);
            assert_eq!(cursor(&r), at);
        }
        Ok(())
    }

    #[test]
    fn link_at_and_line_text_resolve_spans_media_and_tables() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store = ...
            store:replace {
                { id = "msg", lines = {
                    { id = "1", spans = {
                        { text = "See " },
                        { text = "guide", action = "https://example.org/guide", underline = true },
                        { text = " now" },
                    } },
                    { id = "img", media = {
                        width_px = 4, height_px = 2, max_rows = 4,
                        alt = "Chart", action = "image:deadbeef",
                    } },
                } },
                { id = "tbl", markdown_table = "| Name | Link |\n| --- | --- |\n| App | [Docs](https://example.org/docs) |" },
            }
        "#,
        )
        .call::<()>(data.clone())?;
        let opts = lua.create_table()?;
        opts.set("width", 80)?;
        opts.set("height", 20)?;
        let reader =
            lua.create_userdata(Reader::mount(&*data.borrow::<Store>()?, None, opts, 1)?)?;
        lua.load(
            r#"
            local r = ...
            assert(r:line_text({ item = "msg", line = "1", byte = 0 }) == "See guide now")
            assert(r:link_at({ item = "msg", line = "1", byte = 0 }) == nil)
            assert(r:link_at({ item = "msg", line = "1", byte = 4 }) == "https://example.org/guide")
            assert(r:link_at({ item = "msg", line = "1", byte = 8 }) == "https://example.org/guide")
            assert(r:link_at({ item = "msg", line = "1", byte = 9 }) == nil)
            assert(r:link_at({ item = "msg", line = "img", byte = 0 }) == "image:deadbeef")
            local row = r:line_text({ item = "tbl", line = "2", byte = 0 })
            local byte = assert(row:find("Docs", 1, true)) - 1
            assert(r:link_at({ item = "tbl", line = "2", byte = 0 }) == nil)
            assert(r:link_at({ item = "tbl", line = "2", byte = byte }) == "https://example.org/docs")
        "#,
        )
        .call::<()>(reader)?;
        Ok(())
    }

    #[test]
    fn paging_to_a_top_table_reveals_its_border_and_reaches_row_zero() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store = ...
            local items = {
                {
                    id = "tbl",
                    markdown_table = "| Left | Right |\n| --- | --- |\n| ![one](a.jpg) | ![two](b.jpg) |",
                    media = {
                        { id = 1, url = "a.jpg", width_px = 160, height_px = 320, max_rows = 16 },
                        { id = 2, url = "b.jpg", width_px = 160, height_px = 320, max_rows = 16 },
                    },
                },
            }
            for i = 1, 12 do
                items[#items + 1] = { id = "p" .. i, lines = { { id = "1", text = "line " .. i } } }
            end
            store:replace(items)
        "#,
        )
        .call::<()>(data.clone())?;
        let grammar = crate::modal::install(&lua, &lua.create_table()?)?;
        let step = |r: &Reader, target: &str| -> Result<Option<Table>> {
            let cmd = lua.create_userdata(super::Resolved(naive_client::ModalAction {
                target: Target::Primitive(target.into()),
                ..naive_client::ModalAction::new(Op::Move)
            }))?;
            super::input(&lua, &grammar, r, Value::UserData(cmd))
        };
        let mount_wide = |old: Option<&Reader>, wheel: isize| {
            remount(&lua, &data, old, true, |o| {
                o.set("width", 60)?;
                if wheel != 0 {
                    o.set("wheel", wheel)?;
                }
                Ok(())
            })
        };
        let mut r = mount_wide(None, 0)?;
        assert!(r.follow);
        assert!(r.top.as_ref().unwrap().row > 0);
        for _ in 0..10 {
            let Some(res) = step(&r, "half_page_up")? else {
                break;
            };
            r.pending.motion = Some(Motion {
                cursor: Some(Point::read(res.get("cursor")?)?),
                ..Default::default()
            });
            r = mount_wide(Some(&r), 0)?;
        }
        assert_eq!(r.top.as_ref().unwrap().row, 0);
        assert_eq!(cursor(&r), 1);

        r = mount_wide(Some(&r), 1)?;
        assert_eq!(r.top.as_ref().unwrap().row, 1);
        let res = step(&r, "half_page_up")?.expect("top reveal");
        r.pending.motion = Some(Motion {
            cursor: Some(Point::read(res.get("cursor")?)?),
            ..Default::default()
        });
        r = mount_wide(Some(&r), 0)?;
        assert_eq!(r.top.as_ref().unwrap().row, 0);

        for (shape, expected) in [(Shape::Character, "character"), (Shape::Line, "line")] {
            r.pending.motion = Some(Motion {
                cursor: Some(r.layout.start(1)),
                anchor: Some(r.layout.start(1)),
                shape: Some(shape),
                ..Default::default()
            });
            r = mount_wide(Some(&r), 0)?;
            r = mount_wide(Some(&r), 1)?;
            assert_eq!(r.top.as_ref().unwrap().row, 1);
            let res = step(&r, "half_page_up")?.expect("visual top reveal");
            assert_eq!(
                res.get::<Option<String>>("shape")?.as_deref(),
                Some(expected)
            );
            let anchor = Point::read(res.get::<Table>("anchor")?)?;
            assert_eq!(anchor.row, 1);
            r.pending.motion = Some(Motion {
                cursor: Some(Point::read(res.get("cursor")?)?),
                anchor: Some(anchor),
                shape: Some(shape),
                ..Default::default()
            });
            r = mount_wide(Some(&r), 0)?;
            assert_eq!(r.top.as_ref().unwrap().row, 0);
            assert_eq!(r.state.anchor.as_ref().map(|p| p.row), Some(1));
            assert_eq!(r.state.shape, Some(shape));
        }

        r.pending.motion = Some(Motion {
            cursor: Some(r.layout.start(1)),
            ..Default::default()
        });
        r = mount_wide(Some(&r), 0)?;

        for _ in 0..10 {
            let Some(res) = step(&r, "half_page_down")? else {
                break;
            };
            if res.get::<Option<bool>>("follow")? == Some(true) {
                r.pending.follow = Some(true);
            }
            if let Some(c) = res.get::<Option<Table>>("cursor")? {
                r.pending.motion = Some(Motion {
                    cursor: Some(Point::read(c)?),
                    ..Default::default()
                });
            }
            r = mount_wide(Some(&r), 0)?;
            if r.follow {
                break;
            }
        }
        assert!(r.follow);
        Ok(())
    }

    #[test]
    fn noop_fold_navigation_reuses_existing_layout() -> Result<()> {
        let lua = Lua::new();
        let data = lua.create_userdata(Store::default())?;
        lua.load(
            r#"
            local store = ...
            store:replace {
                { id = "file:a", folded = false, marker = { open = { text = "v " }, closed = { text = "> " } }, lines = { { id = "1", text = "a.rs" } } },
                { id = "hunk:1", parent = "file:a", folded = false, marker = { open = { text = "v " }, closed = { text = "> " } }, lines = { { id = "1", text = "@@ -1 +1 @@" } } },
                { id = "line:1", parent = "hunk:1", lines = { { id = "1", text = "+one" } } },
                { id = "file:b", folded = true, marker = { open = { text = "v " }, closed = { text = "> " } }, lines = { { id = "1", text = "b.rs" } } },
                { id = "line:2", parent = "file:b", lines = { { id = "1", text = "+two" } } },
            }
        "#,
        )
        .call::<()>(data.clone())?;
        let store = data.borrow::<Store>()?;
        let mount = |old: Option<&Reader>, nav: Option<&str>| {
            let opts = lua.create_table()?;
            opts.set("width", 40)?;
            opts.set("height", 10)?;
            if let Some(expr) = nav {
                let t: Table = lua.load(expr).eval()?;
                opts.set("navigate", t)?;
            }
            Reader::mount(&store, old, opts, 1)
        };
        let first = mount(None, None)?;
        let jumped_open = mount(
            Some(&first),
            Some("return { item = 'hunk:1', folds = { ['file:a'] = false, ['hunk:1'] = false } }"),
        )?;
        assert!(Rc::ptr_eq(&first.layout, &jumped_open.layout));
        assert_eq!(
            jumped_open
                .layout
                .row(jumped_open.state.cursor.as_ref().unwrap().row)
                .0
                .item
                .id
                .as_ref(),
            "hunk:1"
        );
        let unfolded = mount(
            Some(&jumped_open),
            Some("return { item = 'line:2', folds = { ['file:b'] = false } }"),
        )?;
        assert!(!Rc::ptr_eq(&jumped_open.layout, &unfolded.layout));
        assert_eq!(
            unfolded
                .layout
                .row(unfolded.state.cursor.as_ref().unwrap().row)
                .0
                .item
                .id
                .as_ref(),
            "line:2"
        );
        Ok(())
    }
}
