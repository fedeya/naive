use super::*;
use std::collections::HashSet;

#[derive(PartialEq)]
pub(super) enum Version {
    Text(String),
    Integer(i64),
}

#[derive(PartialEq)]
pub(super) struct Media {
    pub id: Option<naive_ui::MediaId>,
    pub action: Option<Arc<str>>,
    pub size: (u32, u32),
    pub column: usize,
    pub max_rows: u16,
    pub max_columns: u16,
    pub alt: std::sync::Arc<str>,
}
fn media_dimensions(t: &Table, markdown: bool) -> Result<((u32, u32), (u16, u16))> {
    let dimension = |key| match t.get::<Value>(key)? {
        Value::Integer(n @ 1..) if u32::try_from(n).is_ok() => Ok(n as u32),
        _ => Err(Error::runtime("expected a positive media dimension")),
    };
    let size = (dimension("width_px")?, dimension("height_px")?);
    let limit = |key| match dimension(key)? {
        n @ 1..=1000 => Ok(n as u16),
        _ => Err(Error::runtime(format!("media {key} exceeds 1000"))),
    };
    let max_rows = if markdown && !t.contains_key("max_rows")? {
        10
    } else {
        limit("max_rows")?
    };
    let max_columns = if t.contains_key("max_columns")? {
        limit("max_columns")?
    } else {
        1000
    };
    Ok((size, (max_columns, max_rows)))
}

pub(super) fn markdown_media(opts: &Table) -> Result<Vec<naive_ui::MarkdownMedia>> {
    let mut media = Vec::new();
    if let Some(entries) = opts.get::<Option<Table>>("media")? {
        for entry in entries.sequence_values::<Table>() {
            let t = entry?;
            let id = parse_media_id(&t)?;
            let url = match t.get("url")? {
                Value::Nil => None,
                Value::String(s) if !s.as_bytes().is_empty() => {
                    Some(Arc::from(s.to_str()?.as_ref()))
                }
                _ => return Err(Error::runtime("expected a nonempty media URL")),
            };
            let offset = match t.get("offset")? {
                Value::Nil if url.is_some() => None,
                Value::Nil => return Err(Error::runtime("expected a media URL or offset")),
                Value::Integer(n @ 1..) => Some(n as usize),
                _ => return Err(Error::runtime("expected a positive media offset")),
            };
            let (size, bounds) = media_dimensions(&t, true)?;
            media.push(naive_ui::MarkdownMedia {
                id,
                url,
                offset,
                size,
                bounds,
                action: t.get::<Option<String>>("action")?.map(Into::into),
            });
        }
        let mut ids = HashSet::with_capacity(media.len());
        if media
            .iter()
            .filter_map(|m| m.id.as_ref())
            .any(|id| !ids.insert(id))
        {
            return Err(Error::runtime("duplicate Markdown media id"));
        }
        media.sort_by_key(|m| m.offset);
    }
    Ok(media)
}

fn parse_media_id(t: &Table) -> Result<Option<naive_ui::MediaId>> {
    Ok(Some(match t.get("id")? {
        Value::Nil => return Ok(None),
        Value::Integer(n) => naive_ui::MediaId::Integer(n),
        Value::String(s) if !s.as_bytes().is_empty() => {
            naive_ui::MediaId::Text(s.to_str()?.as_ref().into())
        }
        _ => {
            return Err(Error::runtime(
                "expected a nonempty string or integer media id",
            ));
        }
    }))
}

pub(super) fn media_id(lua: &Lua, id: &naive_ui::MediaId) -> Result<Value> {
    Ok(match id {
        naive_ui::MediaId::Integer(n) => Value::Integer(*n),
        naive_ui::MediaId::Text(s) => Value::String(lua.create_string(s.as_bytes())?),
    })
}

impl Media {
    fn parse(t: Table) -> Result<Self> {
        let (size, (max_columns, max_rows)) = media_dimensions(&t, false)?;
        let column = match t.get("column")? {
            Value::Nil => 0,
            Value::Integer(n @ 0..) => n as usize,
            _ => return Err(Error::runtime("expected a nonnegative column")),
        };
        let alt = match t.get("alt")? {
            Value::Nil => std::sync::Arc::default(),
            Value::String(s) if !s.to_str()?.contains(['\r', '\n']) => {
                std::sync::Arc::from(&*s.to_str()?)
            }
            _ => {
                return Err(Error::runtime(
                    "expected a UTF-8 media label without line breaks",
                ));
            }
        };
        Ok(Self {
            id: parse_media_id(&t)?,
            action: t.get::<Option<String>>("action")?.map(Into::into),
            size,
            column,
            max_rows,
            max_columns,
            alt,
        })
    }
}

#[derive(Default, PartialEq)]
pub(super) struct SourceLine {
    pub background: Option<String>,
    pub words: Option<bool>,
    pub padding: bool,
    pub actions: Vec<TextAction>,
    pub media: Option<Box<Media>>,
    pub id: String,
    pub text: String,
    pub spans: Vec<Span>,
    pub replacements: Vec<(std::ops::Range<usize>, String)>,
    pub version: Option<Version>,
    pub prefix: Vec<Span>,
    pub continuation: Vec<Span>,
    pub fill: Option<Span>,
}

impl SourceLine {
    fn push(&mut self, part: &Table) -> Result<()> {
        let span = source_span(part)?;
        let start = self.text.len();
        self.text.push_str(&span.text);
        if let Some(display) = crate::workspace::display(part, &span.text)? {
            self.replacements.push((start..self.text.len(), display));
        }
        self.spans.push(span);
        Ok(())
    }
}

#[derive(Default, PartialEq)]
pub(super) struct Item {
    pub ready: Option<layout::Ready>,
    pub id: Arc<str>,
    pub parent: Option<String>,
    pub lines: Vec<SourceLine>,
    pub table: Option<Box<super::table::TableBlock>>,
    pub has_media: bool,
    pub folded: bool,
    pub foldable: bool,
    pub deferred: usize,
    pub gap: u8,
    pub padding_top: u8,
    pub padding_bottom: u8,
    pub above: Box<[Vec<Span>]>,
    pub below: Box<[Vec<Span>]>,
    pub code: bool,
    pub code_block: Option<Arc<naive_ui::CodeBlock>>,
    pub group: Option<Arc<str>>,
    pub group_end_byte: Option<usize>,
    pub kind: Option<naive_ui::BlockKind>,
    pub start_byte: usize,
    pub end_byte: usize,
    pub expanded: Option<Box<SourceLine>>,
    pub words: bool,
    pub preview: Option<Span>,
    pub open: Option<Span>,
    pub closed: Option<Span>,
    pub leaf: Option<Span>,
}

impl Item {
    pub fn leading_rows(&self) -> usize {
        usize::from(self.gap) + usize::from(self.padding_top) + self.above.len()
    }

    pub fn trailing_rows(&self) -> usize {
        usize::from(self.padding_bottom) + self.below.len()
    }

    /// Compare content settings independently of decorative spacing.
    pub fn same_settings(&self, other: &Self) -> bool {
        let Self {
            id,
            parent,
            kind: _,
            start_byte: _,
            end_byte: _,
            lines: _,
            ready: _,
            table,
            has_media: _,
            folded,
            foldable,
            deferred,
            gap: _,
            padding_top: _,
            padding_bottom: _,
            above: _,
            below: _,
            code,
            code_block,
            group: _,
            group_end_byte: _,
            expanded,
            words,
            preview,
            open,
            closed,
            leaf,
        } = self;
        *id == other.id
            && *deferred == other.deferred
            && *parent == other.parent
            && *table == other.table
            && *folded == other.folded
            && *foldable == other.foldable
            && *code == other.code
            && *code_block == other.code_block
            && *expanded == other.expanded
            && *words == other.words
            && *preview == other.preview
            && *open == other.open
            && *closed == other.closed
            && *leaf == other.leaf
    }
}

fn id(t: &Table) -> Result<String> {
    match t.get::<Value>("id")? {
        Value::String(s) if !s.as_bytes().is_empty() => Ok(s.to_str()?.to_string()),
        _ => Err(Error::runtime("expected a nonempty string ID")),
    }
}
fn span(t: Table) -> Result<Span> {
    let mut run = source_span(&t)?;
    if let Some(text) = crate::workspace::display(&t, &run.text)? {
        run.text = text;
    }
    Ok(run)
}

fn source_span(t: &Table) -> Result<Span> {
    let Value::String(text) = t.get("text")? else {
        return Err(Error::runtime("expected a UTF-8 source line"));
    };
    let text = text.to_str()?.to_string();
    if text.contains(['\n', '\r']) {
        return Err(Error::runtime("expected a UTF-8 source line"));
    }
    let style = match t.get::<Value>("style")? {
        Value::Nil => String::new(),
        Value::String(s) => s.to_str()?.to_string(),
        _ => return Err(Error::runtime("expected a highlight name")),
    };
    let background = match t.get::<Value>("background")? {
        Value::Nil => None,
        Value::String(s) => Some(s.to_str()?.to_string()),
        _ => return Err(Error::runtime("expected a highlight name")),
    };
    Ok(Span {
        text,
        style,
        background,
        bold: t.get("bold")?,
        italic: t.get("italic")?,
    })
}
fn part(t: &Table, k: &str) -> Result<Option<Span>> {
    t.get::<Option<Table>>(k)?.map(span).transpose()
}

/// Decoration outside the source, from one span or an array of them.
pub(super) fn decoration(value: Option<Table>) -> Result<Vec<Span>> {
    match value {
        None => Ok(vec![]),
        Some(t) if t.contains_key("text")? => Ok(vec![span(t)?]),
        Some(t) => t.sequence_values().map(|s| span(s?)).collect(),
    }
}

#[derive(Default)]
pub(super) struct RowDecoration {
    pub suffix: Vec<Span>,
    pub right: Vec<Span>,
    pub fill: Option<Span>,
    pub extend: Option<u16>,
    pub background: Option<String>,
    pub pixels: Option<Arc<naive_ui::PixelRow>>,
    pub graphics: Vec<(u16, Arc<naive_ui::PixelRow>)>,
    pub redraw_after: Option<std::time::Duration>,
}

impl RowDecoration {
    pub fn parse(style: &Table) -> Result<Self> {
        let suffix = decoration(style.get("suffix")?)?;
        let right = decoration(style.get("right")?)?;
        let fill = part(style, "fill")?;
        if let Some(ref run) = fill
            && run.text.width() != 1
        {
            return Err(Error::runtime("expected a one-cell decoration fill"));
        }
        let extend = style.get::<Option<u16>>("extend")?;
        let redraw_after = style
            .get::<Option<u32>>("redraw_after")?
            .map(|ms| std::time::Duration::from_millis(ms.max(1).into()));
        let background = style.raw_get("background")?;
        let pixels = style
            .raw_get::<Option<AnyUserData>>("pixels")?
            .map(|data| {
                data.borrow::<Arc<naive_ui::PixelRow>>()
                    .map(|p| Arc::clone(&p))
            })
            .transpose()?;
        let mut graphics = Vec::new();
        if let Some(images) = style.raw_get::<Option<Table>>("graphics")? {
            for image in images.sequence_values::<Table>() {
                let image = image?;
                let column: u16 = image.raw_get("column")?;
                let data: AnyUserData = image.raw_get("pixels")?;
                let pixels = data.borrow::<Arc<naive_ui::PixelRow>>()?;
                graphics.push((column, Arc::clone(&pixels)));
            }
        }
        Ok(Self {
            suffix,
            right,
            fill,
            extend,
            background,
            pixels,
            graphics,
            redraw_after,
        })
    }

    pub fn merge(&mut self, other: Self) {
        self.suffix.extend(other.suffix);
        self.right.extend(other.right);
        if other.fill.is_some() {
            self.fill = other.fill;
        }
        if other.extend.is_some() {
            self.extend = other.extend;
        }
        if other.background.is_some() {
            self.background = other.background;
        }
        if other.pixels.is_some() {
            self.pixels = other.pixels;
        }
        self.graphics.extend(other.graphics);
        if let Some(delay) = other.redraw_after {
            self.redraw_after = Some(self.redraw_after.map_or(delay, |old| old.min(delay)));
        }
    }

    pub fn apply(
        self,
        line: &mut Line,
        columns: u16,
        final_wrap: bool,
        max_extend: u16,
        redraw_after: &mut Option<std::time::Duration>,
    ) -> u16 {
        if final_wrap {
            decorate_end(&mut line.spans, self.suffix, self.right, self.fill, columns);
        }
        if let Some(delay) = self.redraw_after {
            *redraw_after = Some(redraw_after.map_or(delay, |old| old.min(delay)));
        }
        line.background = self.background;
        if let Some(pixels) = self.pixels {
            let prefix = width(&line.spans).min(u16::MAX as usize) as u16;
            line.graphics.push((prefix, pixels));
        }
        line.graphics.extend(self.graphics);
        self.extend.unwrap_or_default().min(max_extend)
    }
}

fn decorate_end(
    spans: &mut Vec<Span>,
    suffix: Vec<Span>,
    right: Vec<Span>,
    fill: Option<Span>,
    columns: u16,
) {
    spans.extend(suffix);
    if right.is_empty() && fill.is_none() {
        return;
    }
    let room = usize::from(columns).saturating_sub(width(spans));
    let gap = room.checked_sub(width(&right));
    if gap.is_none() && fill.is_none() {
        return;
    }
    let mut run = fill.unwrap_or_else(|| Span {
        text: " ".into(),
        ..Default::default()
    });
    let count = gap.unwrap_or(room);
    if count > 0 {
        run.text = run.text.repeat(count);
        spans.push(run);
    }
    if gap.is_some() {
        spans.extend(right);
    }
}

pub(super) fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.text.width()).sum()
}

struct Block(Rc<Item>);
impl UserData for Block {}

pub(super) fn prepared(lua: &Lua, item: Rc<Item>) -> Result<Table> {
    let t = lua.create_table()?;
    t.set("id", &*item.id)?;
    t.set("parent", item.parent.as_deref())?;
    t.set("code", item.code)?;
    if let Some(block) = &item.code_block {
        let meta = lua.create_table_with_capacity(0, 3)?;
        meta.raw_set("language", &*block.language)?;
        meta.raw_set("text", &*block.text)?;
        let indent = item.lines.first().map_or(0, |line| width(&line.prefix));
        if indent > 0 {
            meta.raw_set("indent", indent)?;
        }
        t.set("code_block", meta)?;
    }
    t.set("end_byte", item.end_byte)?;
    t.set("line_count", item.lines.len())?;
    if let Some(kind) = item.kind {
        use naive_ui::BlockKind::*;
        t.set(
            "kind",
            match kind {
                Paragraph => "paragraph",
                Heading => "heading",
                Code => "code",
                Quote => "quote",
                List => "list",
                Table => "table",
                Rule => "rule",
                Html => "html",
            },
        )?;
        t.set("start_byte", item.start_byte)?;
        t.set("gap", item.gap)?;
    }
    if let Some(group) = &item.group {
        t.set("group", &**group)?;
    }
    if let Some(end) = item.group_end_byte {
        t.set("group_end_byte", end)?;
    }
    t.set("block", Block(item))?;
    Ok(t)
}

pub(super) fn prepare_item(lua: &Lua, t: Table) -> Result<Table> {
    if t.contains_key("resolve")? {
        return Err(Error::runtime("expected a resolved document item"));
    }
    let variants = t.get::<Option<Table>>("by_width")?;
    let item = prepared(lua, parse(t, None)?)?;
    if let Some(variants) = variants {
        item.set("by_width", variants)?;
    }
    Ok(item)
}

fn parse(t: Table, store: Option<&Store>) -> Result<Rc<Item>> {
    if t.contains_key("media")? && !t.contains_key("markdown_table")? {
        return Err(Error::runtime("item media requires markdown_table"));
    }
    if let Some(data) = t.raw_get::<Option<AnyUserData>>("block")? {
        let block = data.borrow::<Block>()?;
        if *block.0.id != id(&t)? || block.0.parent != t.get("parent")? {
            return Err(Error::runtime("changed prepared item ID or parent"));
        }
        return Ok(Rc::clone(&block.0));
    }
    if let Some(count) = t.get::<Option<usize>>("deferred")? {
        if count == 0 || t.contains_key("lines")? || t.contains_key("parent")? {
            return Err(Error::runtime("expected a nonempty deferred page range"));
        }
        return Ok(Rc::new(Item {
            id: id(&t)?.into(),
            deferred: count,
            lines: vec![SourceLine {
                id: "1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }));
    }
    let gap = t.get::<Option<u8>>("gap")?.unwrap_or_default();
    let padding_top = t.get::<Option<u8>>("padding_top")?.unwrap_or_default();
    let padding_bottom = t.get::<Option<u8>>("padding_bottom")?.unwrap_or_default();
    if t.contains_key("gutter")? {
        return Err(Error::runtime("use marker instead of item.gutter"));
    }
    let virtuals = t.get::<Option<Table>>("virt_lines")?;
    if t.contains_key("virt_lines_above")? || virtuals.as_ref().is_some_and(|v| v.raw_len() > 0) {
        return Err(Error::runtime("use virt_lines.above and virt_lines.below"));
    }
    let lines_at = |key: &str| -> Result<Box<[Vec<Span>]>> {
        let Some(virtuals) = &virtuals else {
            return Ok(Box::default());
        };
        let Some(lines) = virtuals.get::<Option<Table>>(key)? else {
            return Ok(Box::default());
        };
        lines
            .sequence_values::<Table>()
            .map(|line| line?.sequence_values::<Table>().map(|s| span(s?)).collect())
            .collect()
    };
    let above = lines_at("above")?;
    let below = lines_at("below")?;
    if let Some(markdown) = t.get::<Option<mlua::LuaString>>("markdown_table")? {
        if t.contains_key("lines")?
            || t.contains_key("marker")?
            || t.contains_key("preview")?
            || t.get::<bool>("folded")?
        {
            return Err(Error::runtime("expected a standalone Markdown table item"));
        }
        let id = id(&t)?;
        let parent = t.get("parent")?;
        let text = markdown.to_str()?;
        let media = markdown_media(&t)?;
        if let Some(store) = store
            && let Some(&i) = store.ids.get(id.as_str())
        {
            let old = &store.items[i];
            if old.parent == parent
                && old.above == above
                && old.below == below
                && (old.gap, old.padding_top, old.padding_bottom)
                    == (gap, padding_top, padding_bottom)
                && old.table.as_ref().is_some_and(|b| {
                    !text.is_empty()
                        && b.markdown == *text
                        && b.media.iter().map(|m| &m.spec).eq(&media)
                })
            {
                return Ok(Rc::clone(old));
            }
        }
        let (block, lines) = super::table::TableBlock::parse(&text, &media)?;
        return Ok(Rc::new(Item {
            ready: None,
            deferred: 0,
            gap,
            padding_top,
            padding_bottom,
            above,
            below,
            code: false,
            code_block: None,
            group: None,
            group_end_byte: None,
            kind: None,
            start_byte: 0,
            end_byte: 0,
            expanded: None,
            id: id.into(),
            parent,
            lines,
            has_media: !block.media.is_empty(),
            table: Some(Box::new(block)),
            foldable: false,
            folded: false,
            words: false,
            open: None,
            closed: None,
            leaf: None,
            preview: None,
        }));
    }
    let mut lines = vec![];
    let mut seen = HashSet::new();
    for row in t.get::<Table>("lines")?.sequence_values::<Table>() {
        let row = row?;
        let name = id(&row)?;
        if !seen.insert(name.clone()) {
            return Err(Error::runtime("duplicate line ID"));
        }
        let media = row
            .get::<Option<Table>>("media")?
            .map(Media::parse)
            .transpose()?
            .map(Box::new);
        let mut content = SourceLine::default();
        if media.is_some() {
            for field in ["text", "spans", "fill"] {
                if row.contains_key(field)? {
                    return Err(Error::runtime("supply media or text content"));
                }
            }
        } else if let Some(parts) = row.get::<Option<Table>>("spans")? {
            if row.contains_key("text")? {
                return Err(Error::runtime("supply text or spans"));
            }
            for part in parts.sequence_values::<Table>() {
                let part = part?;
                let start = content.text.len();
                content.push(&part)?;
                let underline = part.get("underline")?;
                if let Some(value) = part.get::<Option<String>>("action")? {
                    content.actions.push(TextAction {
                        range: start..content.text.len(),
                        value: value.into(),
                        underline,
                    });
                }
            }
        } else {
            content.push(&row)?;
        }
        let version = match row.get("version")? {
            Value::Nil => None,
            Value::Integer(n) => Some(Version::Integer(n)),
            Value::String(s) => Some(Version::Text(s.to_str()?.to_string())),
            _ => return Err(Error::runtime("expected a string or integer version")),
        };
        let prefix = decoration(row.get("prefix")?)?;
        if let Some(spec) = &media
            && width(&prefix) > spec.column
        {
            return Err(Error::runtime("media prefix exceeds its column"));
        }
        let continuation = decoration(row.get("continuation")?)?;
        let fill = part(&row, "fill")?;
        if media
            .as_ref()
            .is_some_and(|spec| width(&continuation) > spec.column)
        {
            return Err(Error::runtime("media continuation exceeds its column"));
        }
        if fill
            .as_ref()
            .is_some_and(|f| f.text.width() != 1 || !content.text.is_empty())
        {
            return Err(Error::runtime("expected a one-cell fill on an empty line"));
        }
        lines.push(SourceLine {
            background: row.get("background")?,
            words: row.get("wrap_words")?,
            padding: row.get("padding")?,
            id: name,
            media,
            version,
            prefix,
            continuation,
            fill,
            ..content
        });
    }
    if lines.is_empty() {
        return Err(Error::runtime("expected at least one line"));
    }
    let expanded = if let Some(values) = t.get::<Option<Vec<Table>>>("expanded")? {
        if lines
            .iter()
            .any(|line| line.media.is_some() || !line.actions.is_empty())
        {
            return Err(Error::runtime("expected a single text header"));
        }
        let mut header = SourceLine::default();
        for part in values {
            header.push(&part)?;
        }
        Some(Box::new(header))
    } else {
        None
    };
    let has_media = lines.iter().any(|l| l.media.is_some());
    let foldable = t.get::<Option<bool>>("foldable")? != Some(false);
    let (open, closed, leaf) = if let Some(g) = t.get::<Option<Table>>("marker")? {
        let open = span(g.get("open")?)?;
        let closed = part(&g, "closed")?;
        let leaf = part(&g, "leaf")?;
        if closed
            .iter()
            .chain(&leaf)
            .any(|s| s.text.width() != open.text.width())
        {
            return Err(Error::runtime("expected equal marker widths"));
        }
        (Some(open), closed, leaf)
    } else {
        (None, None, None)
    };
    Ok(Rc::new(Item {
        ready: None,
        code: false,
        code_block: None,
        group: None,
        group_end_byte: None,
        deferred: 0,
        kind: None,
        start_byte: 0,
        end_byte: 0,
        expanded,
        gap,
        padding_top,
        padding_bottom,
        above,
        below,
        id: id(&t)?.into(),
        table: None,
        lines,
        has_media,
        foldable,
        open,
        closed,
        leaf,
        parent: t.get("parent")?,
        folded: t.get("folded")?,
        words: t.get("wrap_words")?,
        preview: part(&t, "preview")?,
    }))
}

struct Deferred {
    load: Function,
    content: std::cell::OnceCell<Rc<Item>>,
}

#[derive(Clone)]
pub(super) struct Entry {
    base: Rc<Item>,
    lazy: Option<Rc<Deferred>>,
    variants: Option<Rc<HashMap<usize, Rc<Item>>>>,
}

impl std::ops::Deref for Entry {
    type Target = Rc<Item>;
    fn deref(&self) -> &Self::Target {
        &self.base
    }
}

impl Entry {
    fn new(t: Table, store: &Store) -> Result<Self> {
        let lazy = t.get::<Option<Function>>("resolve")?.map(|load| {
            Rc::new(Deferred {
                load,
                content: Default::default(),
            })
        });
        let variants = t.get::<Option<Table>>("by_width")?;
        let base = if lazy.is_some() {
            if t.contains_key("media")? {
                return Err(Error::runtime(
                    "supply media on the resolved Markdown table",
                ));
            }
            Rc::new(Item {
                id: id(&t)?.into(),
                parent: t.get("parent")?,
                ..Default::default()
            })
        } else {
            parse(t, Some(store))?
        };
        let variants = variants
            .map(|table| {
                let mut items = HashMap::new();
                for pair in table.pairs::<usize, Table>() {
                    let (width, variant) = pair?;
                    let item = parse(variant, None)?;
                    if width == 0
                        || lazy.is_some()
                        || item.id != base.id
                        || item.parent != base.parent
                        || item.deferred != 0
                        || base.deferred != 0
                    {
                        return Err(Error::runtime(
                            "expected a width variant with the same identity and parent",
                        ));
                    }
                    items.insert(width, item);
                }
                Ok(Rc::new(items))
            })
            .transpose()?;
        Ok(Self {
            base,
            lazy,
            variants,
        })
    }
    pub fn resolve(&self, width: usize) -> Result<&Rc<Item>> {
        if let Some(item) = self.variants.as_ref().and_then(|v| v.get(&width)) {
            return Ok(item);
        }
        let Some(lazy) = &self.lazy else {
            return Ok(&self.base);
        };
        if let Some(content) = lazy.content.get() {
            return Ok(content);
        }
        let t = lazy.load.call::<Table>(())?;
        let item = parse(t, None)?;
        if item.id != self.id || item.parent != self.parent {
            return Err(Error::runtime("resolved item changed identity or parent"));
        }
        Ok(lazy.content.get_or_init(|| item))
    }
}

#[derive(Default)]
pub(super) struct Store {
    pub revision: u64,
    pub items: Vec<Entry>,
    pub ids: Rc<HashMap<Arc<str>, usize>>,
    pub parents: HashSet<Arc<str>>,
}
impl Store {
    fn commit(&mut self, mut items: Vec<Entry>) -> Result<u64> {
        let mut ids = HashMap::with_capacity(items.len());
        let mut parents = HashSet::new();
        for (i, item) in items.iter_mut().enumerate() {
            if let Some(parent) = &item.parent {
                let Some((key, _)) = ids.get_key_value(parent.as_str()) else {
                    return Err(Error::runtime("parent must precede its children"));
                };
                parents.insert(Arc::clone(key));
            }
            if ids.insert(Arc::clone(&item.id), i).is_some() {
                return Err(Error::runtime("duplicate item ID"));
            }
            if let Some(&j) = self.ids.get(&item.id)
                && !Rc::ptr_eq(&self.items[j], item)
                && self.items[j].lazy.is_none()
                && item.lazy.is_none()
                && self.items[j].variants == item.variants
                && self.items[j].base == item.base
            {
                *item = self.items[j].clone()
            }
        }
        self.items = items;
        self.ids = Rc::new(ids);
        self.parents = parents;
        self.revision += 1;
        Ok(self.revision)
    }
    fn patch(&mut self, base: u64, ops: Table) -> Result<Option<u64>> {
        if base != self.revision {
            return Ok(None);
        }
        for entry in ops.pairs::<String, Table>() {
            let (key, array) = entry?;
            if !matches!(key.as_str(), "updated" | "inserted" | "removed" | "moved") {
                return Err(Error::runtime("unknown patch operation"));
            }
            let len = array.raw_len();
            let mut count = 0;
            for pair in array.pairs::<Value, Value>() {
                if !matches!(pair?.0, Value::Integer(i) if i > 0 && i as usize <= len) {
                    return Err(Error::runtime(format!("expected a dense array for {key}")));
                }
                count += 1;
            }
            if count != len {
                return Err(Error::runtime(format!("expected a dense array for {key}")));
            }
        }
        let mut updates = vec![];
        let mut seen = HashSet::new();
        let mut structural = false;
        for t in ops
            .raw_get::<Option<Vec<Table>>>("updated")?
            .unwrap_or_default()
        {
            let item = Entry::new(t, self)?;
            let i = *self
                .ids
                .get(&item.id)
                .ok_or_else(|| Error::runtime("unknown update"))?;
            if !seen.insert(i) {
                return Err(Error::runtime("duplicate update"));
            }
            structural |= self.items[i].parent != item.parent;
            if self.items[i].lazy.is_some()
                || item.lazy.is_some()
                || self.items[i].variants != item.variants
                || self.items[i].base != item.base
            {
                updates.push((i, item))
            }
        }
        if !structural
            && !ops.contains_key("removed")?
            && !ops.contains_key("inserted")?
            && !ops.contains_key("moved")?
        {
            for (i, item) in updates {
                self.items[i] = item
            }
            self.revision += 1;
            return Ok(Some(self.revision));
        }
        let mut items = self.items.clone();
        for (i, item) in updates {
            items[i] = item
        }
        for key in ops
            .raw_get::<Option<Vec<String>>>("removed")?
            .unwrap_or_default()
        {
            let i = items
                .iter()
                .position(|x| *x.id == key)
                .ok_or_else(|| Error::runtime("unknown removal"))?;
            items.remove(i);
        }
        for op in ["moved", "inserted"] {
            for t in ops.raw_get::<Option<Vec<Table>>>(op)?.unwrap_or_default() {
                let item = if op == "moved" {
                    let key = id(&t)?;
                    let i = items
                        .iter()
                        .position(|x| *x.id == key)
                        .ok_or_else(|| Error::runtime("unknown move"))?;
                    items.remove(i)
                } else {
                    Entry::new(t.get("item")?, self)?
                };
                let at = match t.get::<Value>("index")? {
                    Value::Nil => items.len() + 1,
                    Value::Integer(i) if i > 0 => i as usize,
                    _ => return Err(Error::runtime("invalid patch index")),
                };
                if at == 0 || at > items.len() + 1 {
                    return Err(Error::runtime("invalid patch index"));
                }
                items.insert(at - 1, item);
            }
        }
        self.commit(items).map(Some)
    }
}
impl UserData for Store {
    fn add_methods<M: mlua::UserDataMethods<Self>>(m: &mut M) {
        m.add_method("deferred", |_, s, ()| {
            s.items.iter().try_fold(0usize, |sum, item| {
                sum.checked_add(item.deferred)
                    .ok_or_else(|| Error::runtime("too many deferred pages"))
            })
        });
        m.add_method_mut("replace", |_, s, items: Table| {
            s.commit(
                items
                    .sequence_values::<Table>()
                    .map(|t| Entry::new(t?, s))
                    .collect::<Result<_>>()?,
            )
        });
        m.add_method_mut("patch", |_, s, (base, ops): (u64, Table)| {
            s.patch(base, ops)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deferred_ranges_keep_one_marker_until_loaded() -> Result<()> {
        let lua = Lua::new();
        let input: Table = lua.load(r#"return {id="logs", deferred=100000}"#).eval()?;
        let page = parse(input.clone(), None)?;
        assert_eq!(page.deferred, 100000);
        assert_eq!(page.lines.len(), 1);
        input.set("deferred", 0)?;
        assert!(parse(input.clone(), None).is_err());
        input.set("deferred", 1)?;
        input.set("lines", lua.create_table()?)?;
        assert!(parse(input, None).is_err());
        Ok(())
    }

    #[test]
    fn display_validates_source_and_replacement_before_indexing() -> Result<()> {
        let lua = Lua::new();
        let input: Table = lua.load(r#"return {id="a",lines={{id="b",spans={{text="abc",display="☑"},{text=" defghij"}},continuation={text="  "}}}}"#).eval()?;
        let item = parse(input.clone(), None)?;
        let part = layout::Part::build(&item, 5, false, false, None, None)?;
        assert_eq!(part.source.text(0), "abc defghij");
        assert_eq!(part.rows[0].text, "☑ def");
        assert_eq!(part.rows[1].text, "ghi");
        assert_eq!(part.rows[1].byte, 7);
        assert_eq!(part.rows[1].indent, 2);
        let row: Table = input.get::<Table>("lines")?.get(1)?;
        let span: Table = row.get::<Table>("spans")?.get(1)?;
        for bad in ["", "\r", "x\ny", "\t", "\u{301}"] {
            span.set("display", bad)?;
            assert!(parse(input.clone(), None).is_err());
        }
        span.set("display", lua.create_string([0xff])?)?;
        assert!(parse(input.clone(), None).is_err());
        span.set("display", 42)?;
        assert!(parse(input.clone(), None).is_err());
        span.set("display", "abc")?;
        span.set("text", "")?;
        assert!(parse(input, None).is_err());
        Ok(())
    }

    #[test]
    fn continuation_spans_keep_their_own_width_and_style() -> Result<()> {
        let lua = Lua::new();
        let input: Table = lua.load(r#"return {id="a",lines={{id="b",text="wrap",
            prefix={text="界"},continuation={{text="│",style="muted"},{text="▎",style="warning"}}}}}"#).eval()?;
        let item = parse(input.clone(), None)?;
        let rest = &item.lines[0].continuation;
        assert_eq!(rest[0].style, "muted");
        assert_eq!(rest[1].style, "warning");
        let row: Table = input.get::<Table>("lines")?.get(1)?;
        for (prefix, first, rest) in [("x", 1, 2), ("abc", 3, 2), ("", 0, 2)] {
            row.get::<Table>("prefix")?.set("text", prefix)?;
            row.set("text", "abcdefghij")?;
            let item = parse(input.clone(), None)?;
            let part = layout::Part::build(&item, 6, false, false, None, None)?;
            assert_eq!(part.rows[0].indent, first);
            assert_eq!(part.rows[1].byte, 6 - first);
            assert_eq!(part.rows[1].indent, rest);
            assert_eq!(part.rows[1].text.len(), 6 - rest);
        }
        row.set(
            "continuation",
            lua.load(r#"return {text="│   "}"#).eval::<Table>()?,
        )?;
        let item = parse(input, None)?;
        let part = layout::Part::build(&item, 3, false, false, None, None)?;
        assert_eq!(part.rows[1].indent, 2);
        assert_eq!(part.rows[1].text, "d");
        assert_eq!(part.rows[1].spans[0].text, "│ ");
        Ok(())
    }

    #[test]
    fn table_media_validates_specs_before_preparation() -> Result<()> {
        let lua = Lua::new();
        let prepare = lua.create_function(prepare_item)?;
        lua.load(r#"
            local prepare = ...
            local md = "| A |\n|---|\n| ![alt](x) |"
            local function item(k,v)
                local spec = {id=1,offset=#md-2,width_px=1,height_px=1}
                spec[k]=v
                return prepare {id="t",markdown_table=md,media={spec}}
            end
            assert(item("id","x").block)
            assert(not pcall(item,"offset",nil))
            assert(not pcall(item,"url",""))
            assert(not pcall(prepare,{id="line",lines={{id="x",media={id="",width_px=1,height_px=1,max_rows=1}}}}))
            local media = {{id=1,offset=#md-2,width_px=1,height_px=1}}
            assert(not pcall(prepare,{id="plain",lines={{id="l",text="a"}},media=media}))
            media[2] = media[1]
            assert(not pcall(prepare,{id="duplicate",markdown_table=md,media=media}))
            for k,v in pairs {id="",offset=0,width_px=-1,height_px=1.5,max_rows=1001,max_columns=0} do
                assert(not pcall(item,k,v),k)
            end
        "#).call(prepare)
    }

    #[test]
    fn prepared_items_validate_once_and_keep_their_identity() -> Result<()> {
        let lua = Lua::new();
        let input: Table = lua
            .load(r#"return {id="log", parent="build", lines={{id="1",text="done"}}}"#)
            .eval()?;
        let row: Table = input.get::<Table>("lines")?.get(1)?;
        let ready = prepare_item(&lua, input.clone())?;
        row.set("text", "bad\nline")?;
        assert!(prepare_item(&lua, input).is_err());
        let first = parse(ready.clone(), None)?;
        assert_eq!(first.lines[0].text, "done");
        assert!(Rc::ptr_eq(&first, &parse(ready.clone(), None)?));
        ready.set("parent", "other")?;
        assert!(parse(ready.clone(), None).is_err());
        ready.set("parent", "build")?;
        ready.set("id", "replacement")?;
        assert!(parse(ready, None).is_err());
        Ok(())
    }

    #[test]
    fn span_background_survives_layout_wrapping() -> Result<()> {
        let lua = Lua::new();
        let input: Table = lua
            .load(
                r#"return {
                    id = "diff-row",
                    lines = {{
                        id = "text",
                        spans = {
                            { text = "return ", style = "syntax.keyword", background = "diff.added" },
                            { text = "'missing'", style = "syntax.string", background = "diff.added.word" },
                        },
                    }},
                }"#,
            )
            .eval()?;
        let item = parse(input, None)?;
        assert_eq!(
            item.lines[0].spans[0].background.as_deref(),
            Some("diff.added")
        );
        assert_eq!(
            item.lines[0].spans[1].background.as_deref(),
            Some("diff.added.word")
        );
        let part = layout::Part::build(&item, 10, false, false, None, None)?;
        assert_eq!(part.rows.len(), 2);
        assert_eq!(
            part.rows[0].spans[1].background.as_deref(),
            Some("diff.added.word")
        );
        assert_eq!(
            part.rows[1].spans[0].background.as_deref(),
            Some("diff.added.word")
        );
        assert_eq!(part.rows[1].spans[0].style, "syntax.string");
        Ok(())
    }
}
