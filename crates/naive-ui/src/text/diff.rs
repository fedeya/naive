//! Unified diffs with line numbers. Counts in each hunk header tell its lines
//! apart from file headers, which can start with the same characters.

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
}

/// One source line before any wrapping, highlighting or gutter layout.
pub struct DiffLine<'a> {
    pub text: &'a str,
    pub kind: &'static str,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub path: Option<&'a str>,
}

pub fn parse_diff(text: &str) -> impl Iterator<Item = DiffLine<'_>> {
    let mut hunk: Option<Hunk> = None;
    let mut path = None;
    text.split_inclusive('\n').map(move |raw| {
        let line = raw.trim_end_matches(['\n', '\r']);
        hunk = hunk.take().filter(|h| h.old_left != 0 || h.new_left != 0);
        let mut row = DiffLine {
            text: line,
            kind: "context",
            old_line: None,
            new_line: None,
            path,
        };
        if let Some(next) = Hunk::parse(line) {
            hunk = Some(next);
            row.kind = "hunk";
            return row;
        }
        let sign = line.chars().next().unwrap_or(' ');
        let in_hunk = if let Some(h) = &mut hunk {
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
            true
        } else {
            false
        };
        row.kind = match sign {
            _ if !in_hunk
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
            _ if !in_hunk => "file",
            _ => "context",
        };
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

#[cfg(test)]
mod tests {
    use super::parse_diff;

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

    #[test]
    fn hunk_counts_separate_changes_from_file_headers() {
        let diff = "/app/main.rs\n--- a/main.rs\n+++ b/main.rs\n@@ -9,3 +9,3 @@ fn main\n same\n--- old\n+++ new\n end\n/app/b.rs\n@@ -0,0 +1 @@\n+x\n\\ No newline at end of file";
        let rows: Vec<_> = parse_diff(diff).collect();
        let summary: Vec<_> = rows
            .iter()
            .map(|r| (r.kind, r.old_line, r.new_line, r.path))
            .collect();
        assert_eq!(
            summary,
            [
                ("file", None, None, Some("/app/main.rs")),
                ("header", None, None, Some("main.rs")),
                ("header", None, None, Some("main.rs")),
                ("hunk", None, None, Some("main.rs")),
                ("context", Some(9), Some(9), Some("main.rs")),
                ("removed", Some(10), None, Some("main.rs")),
                ("added", None, Some(10), Some("main.rs")),
                ("context", Some(11), Some(11), Some("main.rs")),
                ("file", None, None, Some("/app/b.rs")),
                ("hunk", None, None, Some("/app/b.rs")),
                ("added", None, Some(1), Some("/app/b.rs")),
                ("note", None, None, Some("/app/b.rs")),
            ]
        );
    }
}
