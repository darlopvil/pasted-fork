//! The generic paste view. Upstream HTML is never shown as is: it is rebuilt
//! as lines of escaped text and plain web links, so nothing upstream wrote
//! (scripts, styles, trackers, odd links) reaches the visitor.

use axum::{body::Body, http::Response};
use ego_tree::NodeRef;
use scraper::{ElementRef, Node};
use serde::Serialize;

use crate::web::{
    error::{self, Error},
    render::{create_html_response, safe_render_template},
};

/// A piece of a line: text, and a link if it is one.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

pub type Line = Vec<Span>;

#[derive(Serialize)]
pub struct Paste {
    /// Name of the upstream service, as shown to the user.
    pub service: &'static str,
    pub title: String,
    /// Short facts shown under the title, such as the date or the views.
    pub meta: Vec<String>,
    pub original_url: String,
    pub lines: Vec<Line>,
    /// Shown in a monospace font, as upstream shows it.
    pub monospace: bool,
}

pub fn render(paste: &Paste) -> Response<Body> {
    safe_render_template("shared/paste.html", paste)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

/// Rebuilds the content of `root` as lines of text and web links.
pub fn lines_from(root: ElementRef) -> Vec<Line> {
    build(root, false)
}

/// Like [`lines_from`], for content shown with its spacing kept (CSS
/// `white-space: pre-wrap`): runs of spaces stay, and newlines in the text
/// start new lines.
pub fn lines_from_preformatted(root: ElementRef) -> Vec<Line> {
    build(root, true)
}

fn build(root: ElementRef, preserve: bool) -> Vec<Line> {
    let mut builder = Builder {
        preserve,
        ..Builder::default()
    };
    builder.walk(*root, 0);
    builder.finish()
}

/// Splits text into plain text and the web addresses in it, made links:
/// upstream sites often turn them into links with a script.
///
/// It reads the text once, so its cost grows with the length of the text
/// whatever the text says.
pub fn linkify(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("http") {
        plain.push_str(&rest[..start]);
        let candidate = &rest[start..];
        let scheme = if candidate.starts_with("https://") {
            8
        } else if candidate.starts_with("http://") {
            7
        } else {
            plain.push_str("http");
            rest = &candidate[4..];
            continue;
        };
        let mut end = candidate
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '[' | ']')
            })
            .unwrap_or(candidate.len());
        // Leave out punctuation that ends the sentence rather than the address.
        let opened = candidate[..end].matches('(').count();
        let mut closed = candidate[..end].matches(')').count();
        while let Some(last) = candidate[..end].chars().last() {
            if last == ')' && closed > opened {
                closed -= 1;
            } else if !matches!(last, '.' | ',' | ';' | ':' | '!' | '?') {
                break;
            }
            end -= last.len_utf8();
        }
        if end <= scheme {
            // Just "https://": not an address.
            plain.push_str(&candidate[..scheme]);
            rest = &candidate[scheme..];
            continue;
        }
        if !plain.is_empty() {
            spans.push(Span {
                text: std::mem::take(&mut plain),
                href: None,
            });
        }
        spans.push(Span {
            text: candidate[..end].to_string(),
            href: Some(candidate[..end].to_string()),
        });
        rest = &candidate[end..];
    }
    plain.push_str(rest);
    if !plain.is_empty() {
        spans.push(Span {
            text: plain,
            href: None,
        });
    }
    spans
}

fn web_link(href: &str) -> Option<String> {
    let href = href.trim();
    (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
}

/// How deep elements may be nested before only their text is kept: without a
/// limit, thousands of nested tags overflow the stack and end the process.
const MAX_DEPTH: usize = 200;

/// Elements that end the current line.
const BLOCKS: &[&str] = &[
    "address",
    "blockquote",
    "dd",
    "div",
    "dl",
    "dt",
    "figcaption",
    "figure",
    "footer",
    "header",
    "hr",
    "li",
    "ol",
    "section",
    "table",
    "tr",
    "ul",
];
/// Blocks that also leave a blank line around them.
const PARAGRAPHS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6", "p"];
/// Elements whose content is never shown.
const SKIPPED: &[&str] = &[
    "button", "iframe", "noscript", "object", "script", "select", "style", "svg", "template",
];

#[derive(Default)]
struct Builder {
    lines: Vec<Line>,
    current: Line,
    /// Keep spacing and newlines, as in `lines_from_preformatted`.
    preserve: bool,
}

impl Builder {
    fn walk(&mut self, node: NodeRef<Node>, depth: usize) {
        for child in node.children() {
            match child.value() {
                Node::Text(text) => self.text_node(text),
                Node::Element(element) => {
                    let name = element.name();
                    if SKIPPED.contains(&name) {
                        continue;
                    }
                    match name {
                        _ if depth >= MAX_DEPTH => {
                            let text: String = ElementRef::wrap(child)
                                .map(|element| element.text().collect())
                                .unwrap_or_default();
                            self.text_node(&text);
                        }
                        "br" => self.newline(),
                        "a" => {
                            let text: String = ElementRef::wrap(child)
                                .map(|a| a.text().collect())
                                .unwrap_or_default();
                            match element.attr("href").and_then(web_link) {
                                Some(href) if !text.trim().is_empty() => self.push(Span {
                                    text: collapse(&text),
                                    href: Some(href),
                                }),
                                _ => self.text(&text, true),
                            }
                        }
                        "pre" | "textarea" => {
                            self.end_line();
                            let text: String = ElementRef::wrap(child)
                                .map(|pre| pre.text().collect())
                                .unwrap_or_default();
                            for (i, line) in text.trim_matches('\n').split('\n').enumerate() {
                                if i > 0 {
                                    self.newline();
                                }
                                self.text(line, false);
                            }
                            self.end_line();
                        }
                        _ if PARAGRAPHS.contains(&name) => {
                            self.blank_line();
                            self.walk(child, depth + 1);
                            self.blank_line();
                        }
                        _ if BLOCKS.contains(&name) => {
                            self.end_line();
                            self.walk(child, depth + 1);
                            self.end_line();
                        }
                        _ => self.walk(child, depth + 1),
                    }
                }
                _ => {}
            }
        }
    }

    /// A text node, laid out as the browser would.
    fn text_node(&mut self, text: &str) {
        if !self.preserve {
            return self.text(text, true);
        }
        for (i, piece) in text.split('\n').enumerate() {
            if i > 0 {
                self.newline();
            }
            self.text(piece, false);
        }
    }

    /// Adds text; `collapse` folds whitespace runs into one space, as a
    /// browser does outside `<pre>`.
    fn text(&mut self, text: &str, collapse_spaces: bool) {
        let mut text = if collapse_spaces {
            collapse(text)
        } else {
            text.to_string()
        };
        if collapse_spaces && self.current.is_empty() {
            text = text.trim_start().to_string();
        }
        if text.is_empty() {
            return;
        }
        for span in linkify(&text) {
            self.push(span);
        }
    }

    fn push(&mut self, span: Span) {
        if let Some(last) = self.current.last_mut()
            && last.href.is_none()
            && span.href.is_none()
        {
            last.text.push_str(&span.text);
            return;
        }
        self.current.push(span);
    }

    /// `<br>`: always starts a new line, even after an empty one.
    fn newline(&mut self) {
        let line = std::mem::take(&mut self.current);
        self.lines.push(line);
    }

    /// End of a block: starts a new line unless already at the start of one.
    fn end_line(&mut self) {
        if !self.current.is_empty() {
            self.newline();
        }
    }

    fn blank_line(&mut self) {
        self.end_line();
        if self.lines.last().is_some_and(|line| !line.is_empty()) {
            self.lines.push(Vec::new());
        }
    }

    fn finish(mut self) -> Vec<Line> {
        self.end_line();
        for line in &mut self.lines {
            if let Some(last) = line.last_mut()
                && last.href.is_none()
            {
                last.text.truncate(last.text.trim_end().len());
            }
            line.retain(|span| !span.text.is_empty());
        }
        // No blank lines at the edges, and never two in a row.
        let mut lines: Vec<Line> = Vec::new();
        for line in self.lines {
            if line.is_empty() && lines.last().is_none_or(|last| last.is_empty()) {
                continue;
            }
            lines.push(line);
        }
        while lines.last().is_some_and(|line| line.is_empty()) {
            lines.pop();
        }
        lines
    }
}

fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(c);
        }
    }
    if space {
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use scraper::{Html, Selector};

    fn lines(html: &str) -> Vec<Line> {
        let doc = Html::parse_fragment(&format!("<div id=\"x\">{html}</div>"));
        let selector = Selector::parse("#x").unwrap();
        lines_from(doc.select(&selector).next().unwrap())
    }

    #[test]
    fn deep_nesting_keeps_the_text_and_the_process() {
        let work = || lines(&format!("{}deep", "<div>".repeat(3000)));
        let lines = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(work)
            .expect("thread")
            .join()
            .expect("no overflow");
        assert_eq!(lines, vec![vec![text("deep")]]);
    }

    #[test]
    fn hostile_text_is_read_in_no_time() {
        // Each of these took from seconds to minutes when the cost grew with
        // the square of the length.
        let start = std::time::Instant::now();
        assert_eq!(linkify(&"http://a ".repeat(100_000)).len(), 200_000);
        assert_eq!(
            linkify(&format!("http://a{}", ")".repeat(1_000_000))).len(),
            2
        );
        assert_eq!(linkify(&"http".repeat(250_000)).len(), 1);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    fn text(t: &str) -> Span {
        Span {
            text: t.to_string(),
            href: None,
        }
    }

    fn link(t: &str, href: &str) -> Span {
        Span {
            text: t.to_string(),
            href: Some(href.to_string()),
        }
    }

    #[test]
    fn pastelink_body() {
        // As served by pastelink.net (December 2026).
        let html = r#"
            <p><a href="https://a.example/1" target="_blank" rel="nofollow">https://a.example/1</a><br /><a href="https://b.example/2" target="_blank" rel="nofollow">https://b.example/2</a></p>
        "#;
        assert_eq!(
            lines(html),
            vec![
                vec![link("https://a.example/1", "https://a.example/1")],
                vec![link("https://b.example/2", "https://b.example/2")],
            ]
        );
    }

    #[test]
    fn text_paragraphs_and_breaks() {
        let html = "<p>  Hello\n   <b>big</b>  world </p><p>Second<br><br>after blank</p>";
        assert_eq!(
            lines(html),
            vec![
                vec![text("Hello big world")],
                vec![],
                vec![text("Second")],
                vec![],
                vec![text("after blank")],
            ]
        );
    }

    #[test]
    fn mixed_text_and_links_on_one_line() {
        let html = r#"<p>Mirror: <a href="https://m.example">here</a> (fast)</p>"#;
        assert_eq!(
            lines(html),
            vec![vec![
                text("Mirror: "),
                link("here", "https://m.example"),
                text(" (fast)"),
            ]]
        );
    }

    #[test]
    fn unsafe_things_never_get_through() {
        let html = r#"<p><a href="javascript:alert(1)">click</a><script>alert(2)</script><style>p{}</style><img src="https://t.example/px.gif" onerror="x()"><iframe src="https://e.example"></iframe>ok</p>"#;
        assert_eq!(lines(html), vec![vec![text("clickok")]]);
    }

    #[test]
    fn preformatted_text_keeps_its_spacing() {
        let html = "<pre>\nfn main() {\n    x();\n}\n</pre>";
        assert_eq!(
            lines(html),
            vec![
                vec![text("fn main() {")],
                vec![text("    x();")],
                vec![text("}")],
            ]
        );
    }

    #[test]
    fn bare_addresses_become_links() {
        let html =
            "<p>See https://a.example/x?y=1, or (http://b.example/p_(1)). Not https:// alone.</p>";
        assert_eq!(
            lines(html),
            vec![vec![
                text("See "),
                link("https://a.example/x?y=1", "https://a.example/x?y=1"),
                text(", or ("),
                link("http://b.example/p_(1)", "http://b.example/p_(1)"),
                text("). Not https:// alone."),
            ]]
        );
    }

    #[test]
    fn controlc_body_keeps_its_spacing() {
        // As served by controlc.com (December 2026).
        let html = r#"<div class="paste-content" tabindex="0">Línea de texto normal.<br>https://example.com/enlace-suelto<br><br><strong>negrita</strong> <em>cursiva</em> <span style="text-decoration:underline">subrayado</span><br>[url=https://example.org/texto]enlace con texto[/url]<br><div class="code-block">codigo   con   espacios<br>  y sangria</div><br>Última línea.</div>"#;
        let doc = Html::parse_fragment(html);
        let root = doc
            .select(&Selector::parse(".paste-content").unwrap())
            .next()
            .unwrap();
        assert_eq!(
            lines_from_preformatted(root),
            vec![
                vec![text("Línea de texto normal.")],
                vec![link(
                    "https://example.com/enlace-suelto",
                    "https://example.com/enlace-suelto"
                )],
                vec![],
                vec![text("negrita cursiva subrayado")],
                vec![
                    text("[url="),
                    link("https://example.org/texto", "https://example.org/texto"),
                    text("]enlace con texto[/url]"),
                ],
                vec![text("codigo   con   espacios")],
                vec![text("  y sangria")],
                vec![],
                vec![text("Última línea.")],
            ]
        );
    }

    #[test]
    fn page_lists_lines_escaped() {
        let html = safe_render_template(
            "shared/paste.html",
            &Paste {
                service: "Example",
                title: "My <paste>".to_string(),
                meta: vec!["Views: 4".to_string()],
                original_url: "https://example.com/abc".to_string(),
                lines: vec![
                    vec![text("<b>not bold</b>")],
                    vec![],
                    vec![link("https://a.example/1", "https://a.example/1")],
                ],
                monospace: true,
            },
        )
        .expect("template renders");
        assert!(html.contains("class=\"body mono\""));
        assert!(html.contains("My &lt;paste&gt;"));
        assert!(html.contains("Views: 4"));
        assert!(html.contains("&lt;b&gt;not bold&lt;/b&gt;"));
        assert!(html.contains("href=\"https://a.example/1\""));
        assert!(html.contains("href=\"https://example.com/abc\""));
    }
}
