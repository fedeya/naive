//! Unified diffs with line numbers. Counts in each hunk header tell its lines
//! apart from file headers, which can start with the same characters.
use super::{MUTED, Run, TextRow, TextStyle, Writer, glyphs, wrap};

struct Hunk {
    old: usize,
    new: usize,
    old_left: usize,
    new_left: usize,
}

impl Hunk {
    /// Parse `@@ -1,2 +3,4 @@`. A missing count means one line.
    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.strip_prefix("@@ -")?.split(' ');
        let mut range = |sign: &str| {
            let range = parts.next()?.trim_start_matches(sign);
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            Some((start.parse().ok()?, count.parse().ok()?))
        };
        let (old, old_left) = range("")?;
        let (new, new_left) = range("+")?;
        Some(Self {
            old,
            new,
            old_left,
            new_left,
        })
    }

    fn last(&self) -> usize {
        let old = self.old.saturating_add(self.old_left);
        old.max(self.new.saturating_add(self.new_left))
    }
}

/// One source line before any wrapping, highlighting or gutter layout.
pub struct DiffLine<'a> {
    pub text: &'a str,
    pub kind: &'static str,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub path: Option<&'a str>,
    start: usize,
    in_hunk: bool,
}

pub fn parse_diff(text: &str) -> impl Iterator<Item = DiffLine<'_>> {
    let mut hunk: Option<Hunk> = None;
    let mut path = None;
    let mut offset = 0;
    text.split_inclusive('\n').map(move |raw| {
        let start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        hunk = hunk.take().filter(|h| h.old_left != 0 || h.new_left != 0);
        let mut row = DiffLine {
            text: line,
            kind: "context",
            old_line: None,
            new_line: None,
            path,
            start,
            in_hunk: false,
        };
        if let Some(next) = Hunk::parse(line) {
            hunk = Some(next);
            row.kind = "hunk";
            return row;
        }
        let sign = line.chars().next().unwrap_or(' ');
        if let Some(h) = &mut hunk {
            row.in_hunk = true;
            if !matches!(sign, '+' | '\\') && h.old_left > 0 {
                row.old_line = Some(h.old);
                h.old = h.old.saturating_add(1);
                h.old_left -= 1;
            }
            if !matches!(sign, '-' | '\\') && h.new_left > 0 {
                row.new_line = Some(h.new);
                h.new = h.new.saturating_add(1);
                h.new_left -= 1;
            }
        }
        row.kind = match sign {
            _ if !row.in_hunk
                && ["+++ ", "--- ", "diff ", "index "]
                    .iter()
                    .any(|h| line.starts_with(h)) =>
            {
                "header"
            }
            '+' => "added",
            '-' => "removed",
            '\\' => "note",
            ' ' => "context",
            _ if !row.in_hunk => "file",
            _ => "context",
        };
        // Paths can come from a transcript adapter or a unified patch.
        // For deletions keep the old path in place of /dev/null.
        let name = match row.kind {
            "file" => Some(line),
            "header" if line.starts_with("diff ") => {
                path = None;
                None
            }
            "header" => line
                .strip_prefix("--- ")
                .or_else(|| line.strip_prefix("+++ "))
                .map(|p| {
                    p.strip_prefix("a/")
                        .or_else(|| p.strip_prefix("b/"))
                        .unwrap_or(p)
                }),
            _ => None,
        };
        if let Some(name) = name
            .and_then(|name| name.split('\t').next())
            .filter(|name| *name != "/dev/null")
        {
            path = Some(name);
        }
        row.path = path;
        row
    })
}

const ADDED: TextStyle = TextStyle::tone("diff.added");
const REMOVED: TextStyle = TextStyle::tone("diff.removed");
const FILE: TextStyle = TextStyle {
    tone: "info",
    bold: true,
    italic: false,
};

pub(super) fn rows(text: &str, width: usize) -> Vec<TextRow> {
    let last = text.lines().filter_map(Hunk::parse).map(|h| h.last()).max();
    let digits = last.map_or(0, |n| n.to_string().len());
    // Line numbers are the first thing to go in a narrow window.
    let digits = if width < digits + 16 { 0 } else { digits };
    let blank_gutter = if digits > 0 {
        " ".repeat(digits + 1)
    } else {
        String::new()
    };
    let registry = limn::lang::all();
    let mut cached_ext: Option<&str> = None;
    let mut cached_grammar: Option<&limn::Grammar> = None;
    let mut writer = Writer::default();
    for row in parse_diff(text) {
        let (style, background) = match row.kind {
            "added" => (ADDED, Some("diff.added")),
            "removed" => (REMOVED, Some("diff.removed")),
            "file" => (FILE, None),
            "context" => (TextStyle::default(), None),
            _ => (MUTED, None),
        };
        let number = row.new_line.or(row.old_line);
        let gutter = (digits > 0 && row.in_hunk).then(|| match number {
            Some(n) => format!("{n:>digits$} "),
            None => blank_gutter.clone(),
        });
        let language = row
            .path
            .filter(|_| number.is_some())
            .and_then(|path| path.rsplit_once('.'))
            .map_or("", |(_, ext)| ext);
        let grammar = if language.is_empty() {
            None
        } else {
            if cached_ext != Some(language) {
                cached_ext = Some(language);
                cached_grammar = registry.lookup(language);
            }
            cached_grammar
        };
        content(
            &mut writer,
            row.text,
            row.start,
            width,
            gutter.as_deref(),
            &blank_gutter,
            (style, background),
            language,
            grammar,
            registry,
        );
    }
    writer.rows
}

#[allow(clippy::too_many_arguments)]
fn content(
    writer: &mut Writer,
    line: &str,
    start: usize,
    width: usize,
    gutter: Option<&str>,
    blank_gutter: &str,
    (style, background): (TextStyle, Option<&'static str>),
    language: &str,
    grammar: Option<&limn::Grammar>,
    registry: &limn::Registry,
) {
    // On a colored row only the sign needs its color.
    let sign = usize::from(background.is_some());
    let rest = if background.is_some() {
        TextStyle::default()
    } else {
        style
    };
    let part = |from: usize, to: usize, style| Run {
        text: line[from..to].into(),
        source: start + from..start + to,
        style,
        added: false,
    };
    let runs = [part(0, sign, style), part(sign, line.len(), rest)];
    let mut glyphs = glyphs(&runs);
    if let Some(grammar) = grammar
        && !glyphs.is_empty()
    {
        // Highlight each changed line independently. Old and new lines
        // are interleaved, and hunks can start in the middle of a file.
        super::syntax::highlight_with_grammar(&mut glyphs[1..], language, grammar, registry);
    }
    let gutter_len = gutter.map_or(0, str::len);
    for (index, range) in wrap(&glyphs, width.saturating_sub(gutter_len).max(1), false)
        .into_iter()
        .enumerate()
    {
        let prefix = if index == 0 {
            gutter.unwrap_or("")
        } else if gutter_len > 0 {
            &blank_gutter[..gutter_len]
        } else {
            ""
        };
        let source = glyphs.get(range.start).map_or(start, |g| g.source);
        let join = super::joined(&glyphs, range.start);
        let tabs = super::tabs(&glyphs[range.clone()], gutter_len);
        let line = glyphs[range].iter().map(|g| (g.text, g.style));
        let parts = [(prefix, MUTED)].into_iter().chain(line);
        writer.push(source, parts, background);
        let row = writer.rows.last_mut().unwrap();
        (row.inset, row.join, row.tabs) = (gutter_len, join, tabs);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        TextFormat,
        tests::{ordered, texts},
    };
    use super::parse_diff;

    #[test]
    fn syntax_follows_the_file_and_leaves_gutters_and_signs_alone() {
        let diff = "/app/a.rs\n@@ -1 +1 @@\n-let x = 1;\n+let x = 2;\n--- a/b.py\n+++ b/b.py\n@@ -0,0 +1 @@\n+def run():\n/app/c.unknown\n@@ -0,0 +1 @@\n+def run():";
        let rows = TextFormat::Diff.rows(diff, 30);
        ordered(&rows);
        for (row, sign, tone) in [
            (&rows[2], "-", "diff.removed"),
            (&rows[3], "+", "diff.added"),
        ] {
            let spans: Vec<_> = row.spans().map(|(s, style)| (s, style.tone)).collect();
            assert_eq!(
                &spans[..3],
                &[("1 ", "muted"), (sign, tone), ("let", "syntax.keyword")]
            );
        }
        assert!(
            rows[7]
                .spans()
                .any(|(s, style)| s == "def" && style.tone == "syntax.keyword")
        );
        assert!(
            rows[10]
                .spans()
                .any(|(s, style)| s == "def run():" && style.tone.is_empty())
        );
    }

    #[test]
    fn hunk_counts_separate_changes_from_file_headers() {
        let diff = "/app/main.rs\n--- a/main.rs\n+++ b/main.rs\n@@ -9,3 +9,3 @@ fn main\n same\n--- old\n+++ new\n end\n/app/b.rs\n@@ -0,0 +1 @@\n+x\n\\ No newline at end of file";
        let rows = TextFormat::Diff.rows(diff, 60);
        ordered(&rows);
        assert_eq!(
            texts(&rows),
            [
                "/app/main.rs",
                "--- a/main.rs",
                "+++ b/main.rs",
                "@@ -9,3 +9,3 @@ fn main",
                " 9  same",
                "10 --- old",
                "10 +++ new",
                "11  end",
                "/app/b.rs",
                "@@ -0,0 +1 @@",
                " 1 +x",
                "\\ No newline at end of file",
            ]
        );
        let backgrounds: Vec<_> = rows.iter().filter_map(|r| r.background).collect();
        assert_eq!(backgrounds, ["diff.removed", "diff.added", "diff.added"]);
        let signs: Vec<_> = rows[5].spans().map(|(t, s)| (t, s.tone)).collect();
        assert_eq!(
            signs,
            [("10 ", "muted"), ("-", "diff.removed"), ("-- old", "")]
        );
    }

    #[test]
    fn long_lines_wrap_beside_their_number() {
        let rows = TextFormat::Diff.rows("@@ -1 +1 @@\n-a\n+0123456789012345678901", 20);
        ordered(&rows);
        let wrapped = ["1 +01234567890123456", "  78901"];
        assert_eq!(texts(&rows)[2..], wrapped);
        assert_eq!(rows[3].background, Some("diff.added"));
        // Without room for numbers, or without a header, the text remains.
        assert_eq!(
            texts(&TextFormat::Diff.rows("@@ -1 +1 @@\n-a", 11))[1],
            "-a"
        );
        assert_eq!(texts(&TextFormat::Diff.rows("-a\n+b", 30)), ["-a", "+b"]);
    }

    #[test]
    fn parse_coordinates_before_layout() {
        let rows: Vec<_> = parse_diff("--- a/src/x.rs\n+++ /dev/null\n@@ -8,2 +2 @@\n--- code\n\\ No newline at end of file\n shared\n@@ -9,0 +4 @@\n+++ code").collect();
        assert_eq!(rows[3].path, Some("src/x.rs"));
        assert_eq!(rows[3].kind, "removed");
        assert_eq!(rows[4].kind, "note");
        assert_eq!(rows[7].kind, "added");
        let coords: Vec<_> = rows[3..].iter().map(|r| (r.old_line, r.new_line)).collect();
        assert_eq!(
            coords,
            [
                (Some(8), None),
                (None, None),
                (Some(9), Some(2)),
                (None, None),
                (None, Some(4))
            ]
        );
    }
}
