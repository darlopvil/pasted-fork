//! Rich upstream content (headings, lists, tables, code...) rebuilt as safe
//! HTML. The upstream HTML is parsed and written out again from scratch:
//! only tags and attributes on the lists below are written, every text and
//! attribute value is escaped, links are kept only if they are web links or
//! anchors within the page, and images go through the media proxy or become
//! links. Scripts, styles, event handlers and anything else never get out.

use ego_tree::NodeRef;
use scraper::{ElementRef, Node};

use crate::web::media;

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

/// Tags written as they are (with the attributes below).
const TAGS: &[&str] = &[
    "a",
    "abbr",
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
    "textarea", "title", "video",
];
/// Tags without content or closing tag.
const VOID: &[&str] = &["br", "hr", "img"];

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
    write_children(*root, options, &mut out);
    out
}

fn write_children(node: NodeRef<Node>, options: &Options, out: &mut String) {
    for child in node.children() {
        match child.value() {
            Node::Text(text) => out.push_str(&escape(text)),
            Node::Element(_) => {
                if let Some(element) = ElementRef::wrap(child) {
                    write_element(element, options, out);
                }
            }
            _ => {}
        }
    }
}

fn write_element(element: ElementRef, options: &Options, out: &mut String) {
    let value = element.value();
    let name = value.name();
    if DROPPED.contains(&name) || value.classes().any(|c| options.skip_classes.contains(&c)) {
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
    if !TAGS.contains(&name) {
        // Unknown tags are unwrapped: their content stays.
        write_children(*element, options, out);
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
                write_children(*element, options, out);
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
    write_children(*element, options, out);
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

fn percent_decode(text: &str) -> String {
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
    fn tables_and_lists_keep_their_shape() {
        let html = r#"<table class="ntable"><thead><tr><th colspan="2">h</th></tr></thead><tbody><tr><td rowspan="x">1</td></tr></tbody></table><ol start="3"><li>a</li></ol>"#;
        assert_eq!(
            clean(html, false),
            r#"<table><thead><tr><th colspan="2">h</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table><ol start="3"><li>a</li></ol>"#
        );
    }
}
