//! Turn what an agent wrote into markup. Treat it as untrusted: the page can
//! approve commands, so none of the text may become a script or load a URL.
use std::fmt::Write;

use limn::TokenKind;
use pulldown_cmark::{CodeBlockKind, CowStr, Event, Options, Parser, Tag, TagEnd, html};

pub fn render(text: &str) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut code: Option<(String, String)> = None;
    let mut links = vec![];
    let events = Parser::new_ext(text, options).filter_map(|event| {
        if let Some((language, source)) = &mut code {
            return match event {
                Event::Text(text) => {
                    source.push_str(&text);
                    None
                }
                Event::End(TagEnd::CodeBlock) => {
                    let markup = highlight(source, language);
                    code = None;
                    Some(Event::Html(markup.into()))
                }
                _ => None,
            };
        }
        Some(match event {
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split([' ', ',']).next().unwrap_or_default().to_owned()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((language, String::new()));
                return None;
            }
            // Show the source of markup instead of running it.
            Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let web = is_web(&dest_url);
                links.push(web);
                Event::InlineHtml(if web {
                    let url = escape(&dest_url);
                    format!("<a href=\"{url}\" target=\"_blank\" rel=\"noopener noreferrer\">")
                        .into()
                } else {
                    // A path only means something on the computer.
                    CowStr::Borrowed("<span class=\"path\">")
                })
            }
            Event::End(TagEnd::Link) => Event::InlineHtml(
                if links.pop() == Some(true) {
                    "</a>"
                } else {
                    "</span>"
                }
                .into(),
            ),
            // Loading an image would tell its server who is reading.
            Event::Start(Tag::Image { .. }) => Event::InlineHtml("<span class=\"path\">".into()),
            Event::End(TagEnd::Image) => Event::InlineHtml("</span>".into()),
            event => event,
        })
    });
    let mut out = String::new();
    html::push_html(&mut out, events);
    // A block that is still streaming has no end yet, but the parser closes it.
    out
}

fn is_web(url: &str) -> bool {
    let url = url.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

fn highlight(source: &str, language: &str) -> String {
    let mut out = String::from("<pre><code>");
    let registry = limn::lang::all();
    match registry.lookup(language) {
        Some(grammar) => {
            let mut at = 0;
            limn::each_token(source, Some(grammar), Some(registry), |token| {
                let end = token.end as usize;
                let Some(text) = source.get(at..end) else {
                    return;
                };
                at = end;
                match class(token.kind) {
                    "" => out.push_str(&escape(text)),
                    class => {
                        let _ = write!(out, "<span class=\"{class}\">{}</span>", escape(text));
                    }
                }
            });
            out.push_str(&escape(&source[at..]));
        }
        None => out.push_str(&escape(source)),
    }
    out.push_str("</code></pre>\n");
    out
}

fn class(kind: TokenKind) -> &'static str {
    use TokenKind::*;
    match kind {
        Keyword | Section => "k",
        Func | Property => "f",
        String | Inserted => "s",
        Number | Constant | Escape => "n",
        Type => "t",
        Deleted | Error => "d",
        Comment => "c",
        Plain | Variable | Operator | Punctuation => "",
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_text_cannot_run_scripts_or_load_urls() {
        for text in [
            "<script>alert(1)</script>",
            "hi <img src=x onerror=alert(1)>",
            "[a](javascript:alert(1))",
            "[a](JaVaScRiPt:alert(1))",
            "[a](data:text/html,x)",
            "![a](https://example.com/pixel.png)",
            "[![a](https://example.com/x.png)](javascript:x)",
            "```html\n<script>alert(1)</script>\n```",
            "```\"><script>\n<script>\n```",
            "[a](https://e.com/\"onclick=\"alert(1))",
        ] {
            let out = render(text);
            for bad in [
                "<script",
                "<img",
                "href=\"javascript",
                "href=\"data",
                "\"onclick",
            ] {
                assert!(!out.to_lowercase().contains(bad), "{text} became {out}");
            }
        }
    }

    #[test]
    fn markdown_keeps_its_structure_while_it_streams() {
        let out = render("# Title\n\nSee [docs](https://e.com/?a=1&b=2) and [a file](src/a.rs)");
        assert!(out.contains("<h1>Title</h1>"));
        assert!(out.contains("href=\"https://e.com/?a=1&amp;b=2\" target=\"_blank\""));
        assert!(out.contains("<span class=\"path\">a file</span>"), "{out}");
        let out = render("```rust\nfn main() { \"ñ<\" }");
        assert!(out.contains("<span class=\"k\">fn</span>"), "{out}");
        assert!(
            out.contains("ñ&lt;") && out.ends_with("</code></pre>\n"),
            "{out}"
        );
    }
}
