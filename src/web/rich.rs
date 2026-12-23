//! Rich upstream content (headings, lists, tables, code...) rebuilt as safe
//! HTML. The upstream HTML is parsed and written out again from scratch:
//! only tags and attributes on the lists below are written, every text and
//! attribute value is escaped, links are kept only if they are web links or
//! anchors within the page, and images go through the media proxy or become
//! links. Scripts, styles, event handlers and anything else never get out.

use axum::{body::Body, http::Response};
use ego_tree::NodeRef;
use scraper::{ElementRef, Node};
use serde::Serialize;

use crate::web::{
    error::{self, Error},
    media,
    render::{create_html_response, safe_render_template},
};

/// A page of rich content, as rebuilt by [`sanitize`].
#[derive(Serialize)]
pub struct RichPage {
    /// Name of the upstream service, as shown to the user.
    pub service: &'static str,
    pub title: String,
    /// Show the title as the page heading, for content that doesn't start
    /// with its own.
    pub show_title: bool,
    pub author: Option<Author>,
    /// Short facts such as the date or the views.
    pub meta: Vec<String>,
    /// The author's content warning, shown above the content.
    pub warning: Option<String>,
    /// Safe HTML from [`sanitize`]: it is written to the page as is.
    pub body: String,
    pub original_url: String,
}

#[derive(Serialize)]
pub struct Author {
    pub name: String,
    /// Only web links.
    pub url: Option<String>,
}

pub fn render(page: &RichPage) -> Response<Body> {
    safe_render_template("shared/rich.html", page)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

/// What a provider decides while its content is rebuilt.
pub struct Options<'a> {
    /// Rewrites a web link, such as one to another page of the same service
    /// into this site's address for it. Called for `http(s)` and relative
    /// links; `None` keeps the link's text without the link.
    pub link: &'a dyn Fn(&str) -> Option<String>,
    /// Elements with any of these classes are left out, content and all.
    pub skip_classes: &'a [&'a str],
    /// Classes kept on the written elements, for the page's own styles.
    pub keep_classes: &'a [&'a str],
    /// Writes an element in its own way, returning safe HTML (built with
    /// [`escape`]), or `None` to write it as usual.
    pub replace: &'a dyn Fn(ElementRef) -> Option<String>,
    /// Prefix for element ids, so they can't clash with this site's own.
    pub id_prefix: &'a str,
    /// Show images folded, loaded only when opened, as for content with a
    /// sensitive content warning.
    pub fold_images: bool,
}

/// How deep elements may be nested. Real pages stay far below; without a
/// limit, a page made of thousands of nested tags overflows the stack, which
/// ends the whole process.
const MAX_DEPTH: usize = 200;

/// Tags written as they are (with the attributes below).
const TAGS: &[&str] = &[
    "a",
    "abbr",
    "aside",
    "b",
    "blockquote",
    "br",
    "caption",
    "code",
    "dd",
    "del",
    "details",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "u",
    "ul",
];
/// Tags left out together with their content.
const DROPPED: &[&str] = &[
    "audio", "button", "canvas", "embed", "form", "head", "iframe", "input", "link", "math",
    "meta", "noscript", "object", "script", "select", "source", "style", "svg", "template",
    "textarea", "title",
];
/// Tags without content or closing tag.
const VOID: &[&str] = &["br", "hr", "img"];

/// Whether a page has so many tags open at once that just reading it would
/// take seconds or minutes: the parser's cost grows with the square of the
/// nesting. A quick count, without parsing.
pub fn too_deep(html: &str) -> bool {
    const LIMIT: usize = 5000;
    let mut open: usize = 0;
    for tag in html.split('<').skip(1) {
        let bytes = tag.as_bytes();
        match bytes.first() {
            Some(b'/') => open = open.saturating_sub(1),
            Some(first) if first.is_ascii_alphabetic() => {
                let name = tag
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .unwrap_or_default();
                let alone = matches!(
                    name,
                    "area"
                        | "base"
                        | "br"
                        | "col"
                        | "embed"
                        | "hr"
                        | "img"
                        | "input"
                        | "link"
                        | "meta"
                        | "source"
                        | "track"
                        | "wbr"
                ) || tag.split('>').next().is_some_and(|tag| tag.ends_with('/'));
                if !alone {
                    open += 1;
                }
            }
            _ => {}
        }
        if open > LIMIT {
            return true;
        }
    }
    false
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Rebuilds the content of `root` (not `root` itself) as safe HTML.
pub fn sanitize(root: ElementRef, options: &Options) -> String {
    let mut out = String::new();
    write_children(*root, options, 0, &mut out);
    out
}

fn write_children(node: NodeRef<Node>, options: &Options, depth: usize, out: &mut String) {
    for child in node.children() {
        match child.value() {
            Node::Text(text) => out.push_str(&escape(text)),
            Node::Element(_) => {
                if let Some(element) = ElementRef::wrap(child) {
                    write_element(element, options, depth + 1, out);
                }
            }
            _ => {}
        }
    }
}

fn write_element(element: ElementRef, options: &Options, depth: usize, out: &mut String) {
    let value = element.value();
    let name = value.name();
    if DROPPED.contains(&name) || value.classes().any(|c| options.skip_classes.contains(&c)) {
        return;
    }
    if depth > MAX_DEPTH {
        // Too deep to keep the markup: only its text.
        for text in element.text() {
            out.push_str(&escape(text));
        }
        return;
    }
    if let Some(html) = (options.replace)(element) {
        out.push_str(&html);
        return;
    }
    if name == "img" {
        write_image(element, options, out);
        return;
    }
    if name == "video" {
        write_video(element, out);
        return;
    }
    if !TAGS.contains(&name) {
        // Unknown tags are unwrapped: their content stays.
        write_children(*element, options, depth, out);
        return;
    }

    let mut attributes = Vec::new();
    if name == "a" {
        match value.attr("href").and_then(|href| link(href, options)) {
            Some((href, external)) => {
                attributes.push(("href", href));
                if external {
                    attributes.push(("rel", "noopener noreferrer nofollow".to_string()));
                }
            }
            // A link that isn't kept is just its text.
            None => {
                write_children(*element, options, depth, out);
                return;
            }
        }
    }
    if let Some(id) = value.attr("id").filter(|id| !id.is_empty()) {
        attributes.push(("id", format!("{}{id}", options.id_prefix)));
    }
    let classes: Vec<&str> = value
        .classes()
        .filter(|c| options.keep_classes.contains(c))
        .collect();
    if !classes.is_empty() {
        attributes.push(("class", classes.join(" ")));
    }
    for attr in ["colspan", "rowspan", "start", "open", "title"] {
        if let Some(v) = value.attr(attr) {
            let ok = match attr {
                "title" => true,
                "open" => name == "details",
                _ => v.bytes().all(|b| b.is_ascii_digit()) && !v.is_empty() && v.len() <= 4,
            };
            if ok {
                attributes.push((attr, v.to_string()));
            }
        }
    }

    out.push('<');
    out.push_str(name);
    for (attr, v) in &attributes {
        out.push_str(&format!(" {attr}=\"{}\"", escape(v)));
    }
    out.push('>');
    if VOID.contains(&name) {
        return;
    }
    write_children(*element, options, depth, out);
    out.push_str(&format!("</{name}>"));
}

/// A link's new address, and whether it leaves this site.
fn link(href: &str, options: &Options) -> Option<(String, bool)> {
    let href = href.trim();
    if let Some(fragment) = href.strip_prefix('#') {
        let fragment = percent_decode(fragment);
        return Some((format!("#{}{}", options.id_prefix, fragment), false));
    }
    let web = href.starts_with("https://") || href.starts_with("http://");
    if !web && !href.starts_with('/') {
        return None;
    }
    let target = (options.link)(href)?;
    let external = target.starts_with("https://") || target.starts_with("http://");
    Some((target, external))
}

fn write_image(element: ElementRef, options: &Options, out: &mut String) {
    let value = element.value();
    let Some(src) = value.attr("src").map(str::trim) else {
        return;
    };
    let alt = value.attr("alt").unwrap_or_default().trim();
    let label = if alt.is_empty() { src } else { alt };
    let Some(proxied) = media::proxied(src) else {
        // Not from a known host: a link, never loaded on its own.
        if src.starts_with("https://") || src.starts_with("http://") {
            out.push_str(&format!(
                "<a href=\"{}\" rel=\"noopener noreferrer nofollow\">[external media: {}]</a>",
                escape(src),
                escape(label)
            ));
        }
        return;
    };
    let img = format!(
        "<img src=\"{}\" alt=\"{}\" loading=\"lazy\">",
        escape(&proxied),
        escape(alt)
    );
    if options.fold_images {
        out.push_str(&format!(
            "<details class=\"folded-media\"><summary>Show image: {}</summary>{img}</details>",
            escape(label)
        ));
    } else {
        out.push_str(&img);
    }
}

fn write_video(element: ElementRef, out: &mut String) {
    let Some(src) = element.value().attr("src").map(str::trim) else {
        return;
    };
    match media::proxied(src) {
        // Nothing is downloaded until it is played.
        Some(proxied) => out.push_str(&format!(
            "<video controls preload=\"none\" src=\"{}\"></video>",
            escape(&proxied)
        )),
        None if src.starts_with("https://") || src.starts_with("http://") => {
            out.push_str(&format!(
                "<a href=\"{}\" rel=\"noopener noreferrer nofollow\">[external media: {}]</a>",
                escape(src),
                escape(src)
            ))
        }
        None => {}
    }
}

pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use scraper::{Html, Selector};

    #[test]
    fn pages_too_deep_to_read_are_told_apart() {
        assert!(too_deep(&"<div>".repeat(50_000)));
        assert!(!too_deep(
            &"<p class=\"a\">x<br>y</p><img src=\"/a\">".repeat(50_000)
        ));
        assert!(!too_deep(&"<path d=\"M0\"/>".repeat(50_000)));
        assert!(!too_deep("a < b <!-- c --> <"));
    }

    #[test]
    fn deep_nesting_keeps_the_text_and_the_process() {
        // Half the stack of the server's threads, to leave no doubt.
        let work = || clean(&format!("{}deep", "<div>".repeat(3000)), false);
        let html = std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(work)
            .expect("thread")
            .join()
            .expect("no overflow");
        assert!(html.contains("deep"));
        assert!(html.matches("<div>").count() <= MAX_DEPTH);
    }

    fn clean(html: &str, fold_images: bool) -> String {
        let doc = Html::parse_fragment(&format!("<div id=\"root\">{html}</div>"));
        let root = doc
            .select(&Selector::parse("#root").unwrap())
            .next()
            .unwrap();
        let link = |href: &str| -> Option<String> {
            Some(match href.strip_prefix("https://site.example/") {
                Some(path) => format!("/site/{path}"),
                None => href.to_string(),
            })
        };
        let replace = |_: ElementRef| -> Option<String> { None };
        sanitize(
            root,
            &Options {
                link: &link,
                skip_classes: &["headerlink"],
                keep_classes: &["note"],
                replace: &replace,
                id_prefix: "r-",
                fold_images,
            },
        )
    }

    #[test]
    fn dangerous_things_never_get_out() {
        let html = r#"<p onclick="x()" style="color:red">hi<script>evil()</script><style>p{}</style>
<a href="javascript:alert(1)">js</a><a href="data:text/html,x">data</a><iframe src="https://e.example"></iframe>
<img src="x" onerror="y()"><svg onload="z()"><circle/></svg><form><input value="a"></form><marquee>m</marquee></p>"#;
        let out = clean(html, false);
        for bad in [
            "onclick",
            "style",
            "script",
            "evil",
            "javascript",
            "data:",
            "iframe",
            "onerror",
            "svg",
            "onload",
            "<form",
            "<input",
            "marquee",
        ] {
            assert!(!out.contains(bad), "{bad} in {out}");
        }
        assert!(out.contains("<p>hi"));
        assert!(out.contains("js"));
    }

    #[test]
    fn unknown_tags_keep_their_content() {
        assert_eq!(clean("<p><marquee>m</marquee></p>", false), "<p>m</p>");
    }

    #[test]
    fn text_and_attributes_are_escaped() {
        let out = clean(r#"<p title="a&quot;><b>">1 &lt; 2 &amp; "q"</p>"#, false);
        assert_eq!(
            out,
            r#"<p title="a&quot;&gt;&lt;b&gt;">1 &lt; 2 &amp; &quot;q&quot;</p>"#
        );
    }

    #[test]
    fn links_anchors_ids_and_classes() {
        let html = r##"<h1 id="título">Título<a class="headerlink" href="#t%C3%ADtulo"> </a></h1>
<div class="admonition note"><a class="external" href="https://example.com/x" target="_blank">ext</a>
<a href="https://site.example/page">same site</a> <a href="#t%C3%ADtulo">top</a> <a href="mailto:a@b.c">mail</a></div>"##;
        let out = clean(html, false);
        assert!(out.contains(r#"<h1 id="r-título">Título</h1>"#), "{out}");
        assert!(out.contains(r#"<div class="note">"#), "{out}");
        assert!(out.contains(
            r#"<a href="https://example.com/x" rel="noopener noreferrer nofollow">ext</a>"#
        ));
        assert!(
            out.contains(r#"<a href="/site/page">same site</a>"#),
            "{out}"
        );
        assert!(out.contains("<a href=\"#r-título\">top</a>"), "{out}");
        assert!(out.contains(" mail</div>"), "{out}");
        assert!(!out.contains("target"));
    }

    #[test]
    fn images_go_through_the_proxy_or_become_links() {
        let html = r#"<p><img alt="ok" src="https://upload.wikimedia.org/a.png" style=""><img alt="other" src="https://tracker.example/p.gif"></p>"#;
        let out = clean(html, false);
        assert!(out.contains(
            r#"<img src="/proxy?url=https%3A%2F%2Fupload.wikimedia.org%2Fa.png" alt="ok" loading="lazy">"#
        ), "{out}");
        assert!(out.contains(
            r#"<a href="https://tracker.example/p.gif" rel="noopener noreferrer nofollow">[external media: other]</a>"#
        ), "{out}");
        assert!(!out.contains("tracker.example/p.gif\" alt"));

        let folded = clean(html, true);
        assert!(
            folded
                .contains("<details class=\"folded-media\"><summary>Show image: ok</summary><img"),
            "{folded}"
        );
    }

    #[test]
    fn videos_wait_to_be_played() {
        let html = r#"<figure><video src="https://telegra.ph/file/a.mp4" autoplay></video><video src="https://other.example/b.mp4"></video></figure>"#;
        assert_eq!(
            clean(html, false),
            concat!(
                r#"<figure><video controls preload="none" src="/proxy?url=https%3A%2F%2Ftelegra.ph%2Ffile%2Fa.mp4"></video>"#,
                r#"<a href="https://other.example/b.mp4" rel="noopener noreferrer nofollow">[external media: https://other.example/b.mp4]</a></figure>"#
            )
        );
    }

    #[test]
    fn page_writes_the_body_as_is_and_escapes_the_rest() {
        let html = safe_render_template(
            "shared/rich.html",
            &RichPage {
                service: "Example",
                title: "<T>".to_string(),
                show_title: true,
                author: Some(Author {
                    name: "<A>".to_string(),
                    url: Some("https://example.com/a".to_string()),
                }),
                meta: vec!["Views: 1".to_string()],
                warning: Some("Sensitive Content: <b>careful</b>".to_string()),
                body: "<h1 id=\"r-x\">X</h1>".to_string(),
                original_url: "https://example.com/abc".to_string(),
            },
        )
        .expect("template renders");
        assert!(html.contains("<h1>&lt;T&gt;</h1>"));
        assert!(html.contains("<h1 id=\"r-x\">X</h1>"));
        assert!(html.contains("Sensitive Content: &lt;b&gt;careful&lt;/b&gt;"));
        assert!(html.contains(
            r#"<a href="https://example.com/a" rel="noreferrer noopener nofollow">&lt;A&gt;</a>"#
        ));
        assert!(html.contains("Views: 1"));
        assert!(html.contains("Open the original on Example"));
    }

    #[test]
    fn tables_and_lists_keep_their_shape() {
        let html = r#"<table class="ntable"><thead><tr><th colspan="2">h</th></tr></thead><tbody><tr><td rowspan="x">1</td></tr></tbody></table><ol start="3"><li>a</li></ol>"#;
        assert_eq!(
            clean(html, false),
            r#"<table><thead><tr><th colspan="2">h</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table><ol start="3"><li>a</li></ol>"#
        );
    }
}
