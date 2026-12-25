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
    let mut writer = Writer::default();
    let mut hunk: Option<Hunk> = None;
    let mut language = "";
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        if let Some(next) = Hunk::parse(line) {
            hunk = Some(next);
            content(&mut writer, line, start, width, None, (MUTED, None), "");
            continue;
        }
        hunk = hunk.filter(|h| h.old_left + h.new_left > 0);
        let sign = line.chars().next().unwrap_or(' ');
        let mut number = None;
        if let Some(hunk) = &mut hunk {
            if sign != '\\' {
                number = Some(if sign == '-' { hunk.old } else { hunk.new });
            }
            if !matches!(sign, '+' | '\\') {
                hunk.old += 1;
                hunk.old_left = hunk.old_left.saturating_sub(1);
            }
            if !matches!(sign, '-' | '\\') {
                hunk.new += 1;
                hunk.new_left = hunk.new_left.saturating_sub(1);
            }
        }
        let header = ["+++ ", "--- ", "diff ", "index "];
        let (style, background) = match sign {
            _ if hunk.is_none() && header.iter().any(|h| line.starts_with(h)) => (MUTED, None),
            '+' => (ADDED, Some("diff.added")),
            '-' => (REMOVED, Some("diff.removed")),
            ' ' => (TextStyle::default(), None),
            _ if hunk.is_none() => (FILE, None),
            '\\' => (MUTED, None),
            _ => (TextStyle::default(), None),
        };
        // Adapters supply a path before each file. Unified diffs can also
        // identify it in the file headers, including deletions to /dev/null.
        if hunk.is_none() && (style == FILE || line.starts_with("--- ") || line.starts_with("+++ "))
        {
            let path = line.split('\t').next().unwrap_or_default();
            if !path.ends_with("/dev/null") {
                language = path.rsplit_once('.').map_or("", |(_, ext)| ext);
            }
        }
        let gutter = (digits > 0 && hunk.is_some()).then(|| {
            let number = number.map(|n| n.to_string()).unwrap_or_default();
            format!("{number:>digits$} ")
        });
        let syntax = if hunk.is_some() && matches!(sign, ' ' | '+' | '-') {
            language
        } else {
            ""
        };
        content(
            &mut writer,
            line,
            start,
            width,
            gutter,
            (style, background),
            syntax,
        );
    }
    writer.rows
}

fn content(
    writer: &mut Writer,
    line: &str,
    start: usize,
    width: usize,
    gutter: Option<String>,
    (style, background): (TextStyle, Option<&'static str>),
    language: &str,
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
    };
    let runs = [part(0, sign, style), part(sign, line.len(), rest)];
    let mut glyphs = glyphs(&runs);
    if !language.is_empty() && !glyphs.is_empty() {
        // Highlight each changed line independently. Old and new lines
        // are interleaved, and hunks can start in the middle of a file.
        super::syntax::highlight(&mut glyphs[1..], language);
    }
    let mut gutter = gutter.unwrap_or_default();
    for range in wrap(&glyphs, width.saturating_sub(gutter.len()).max(1), false) {
        let source = glyphs.get(range.start).map_or(start, |g| g.source);
        let join = super::joined(&glyphs, range.start);
        let tabs = super::tabs(&glyphs[range.clone()], gutter.len());
        let line = glyphs[range].iter().map(|g| (g.text, g.style));
        let parts = [(gutter.as_str(), MUTED)].into_iter().chain(line);
        writer.push(source, parts, background);
        let row = writer.rows.last_mut().unwrap();
        (row.inset, row.join, row.tabs) = (gutter.len(), join, tabs);
        gutter = " ".repeat(gutter.len());
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        TextFormat,
        tests::{ordered, texts},
    };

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
}
