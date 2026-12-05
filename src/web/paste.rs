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
}

pub fn render(paste: &Paste) -> Response<Body> {
    safe_render_template("shared/paste.html", paste)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

/// Rebuilds the content of `root` as lines of text and web links.
pub fn lines_from(root: ElementRef) -> Vec<Line> {
    let mut builder = Builder::default();
    builder.walk(*root);
    builder.finish()
}

fn web_link(href: &str) -> Option<String> {
    let href = href.trim();
    (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
}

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
}

impl Builder {
    fn walk(&mut self, node: NodeRef<Node>) {
        for child in node.children() {
            match child.value() {
                Node::Text(text) => self.text(text, true),
                Node::Element(element) => {
                    let name = element.name();
                    if SKIPPED.contains(&name) {
                        continue;
                    }
                    match name {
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
                            self.walk(child);
                            self.blank_line();
                        }
                        _ if BLOCKS.contains(&name) => {
                            self.end_line();
                            self.walk(child);
                            self.end_line();
                        }
                        _ => self.walk(child),
                    }
                }
                _ => {}
            }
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
        self.push(Span { text, href: None });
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
            },
        )
        .expect("template renders");
        assert!(html.contains("My &lt;paste&gt;"));
        assert!(html.contains("Views: 4"));
        assert!(html.contains("&lt;b&gt;not bold&lt;/b&gt;"));
        assert!(html.contains("href=\"https://a.example/1\""));
        assert!(html.contains("href=\"https://example.com/abc\""));
    }
}
