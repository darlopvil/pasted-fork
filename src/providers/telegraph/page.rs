//! Reads Telegraph pages from its public API.

use std::collections::BTreeMap;

use scraper::{Html, Selector};
use serde::Deserialize;

use crate::web::rich::{self, Options, escape};

const ORIGIN: &str = "https://telegra.ph";

#[derive(Deserialize)]
struct Reply {
    ok: bool,
    error: Option<String>,
    result: Option<PageData>,
}

#[derive(Deserialize)]
struct PageData {
    title: String,
    author_name: Option<String>,
    author_url: Option<String>,
    views: Option<u64>,
    content: Option<Vec<Node>>,
}

/// A node of Telegraph's content tree: text, or an element.
#[derive(Deserialize)]
#[serde(untagged)]
enum Node {
    Text(String),
    Element {
        tag: String,
        #[serde(default)]
        attrs: BTreeMap<String, String>,
        #[serde(default)]
        children: Vec<Node>,
    },
}

#[derive(Debug, PartialEq)]
pub struct Page {
    pub title: String,
    pub author_name: Option<String>,
    pub author_url: Option<String>,
    pub views: Option<u64>,
    /// Safe HTML, rebuilt by [`rich::sanitize`].
    pub body: String,
}

#[derive(Debug, PartialEq)]
pub enum Parsed {
    Page(Page),
    NotFound,
    /// Telegraph's error code, or why the answer couldn't be read.
    Error(String),
}

/// Telegraph's `/embed/youtube?url=...` and the like: the embedded address.
fn embedded(src: &str) -> String {
    if src.starts_with("/embed/")
        && let Some(query) = src.split_once('?').map(|(_, query)| query)
    {
        for pair in query.split('&') {
            if let Some(value) = pair.strip_prefix("url=") {
                return percent_decode(value);
            }
        }
    }
    absolute(src)
}

/// Telegraph files (`/file/...`) live on its own domain.
fn absolute(src: &str) -> String {
    if src.starts_with('/') && !src.starts_with("//") {
        format!("{ORIGIN}{src}")
    } else {
        src.to_string()
    }
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if let Some(byte) = text
                    .get(i + 1..i + 3)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                {
                    out.push(byte);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            byte => out.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Writes the content tree as HTML for [`rich::sanitize`], which then keeps
/// only what its allow-list permits. Embeds become links: they need
/// JavaScript and would load third parties.
fn write(nodes: &[Node], out: &mut String) {
    for node in nodes {
        match node {
            Node::Text(text) => out.push_str(&escape(text)),
            Node::Element {
                tag,
                attrs,
                children,
            } => {
                let tag = tag.to_ascii_lowercase();
                if !tag.bytes().all(|b| b.is_ascii_alphanumeric()) {
                    continue;
                }
                if tag == "iframe" {
                    if let Some(src) = attrs.get("src") {
                        let url = embedded(src);
                        out.push_str(&format!(
                            "<a href=\"{}\">[embedded media: {}]</a>",
                            escape(&url),
                            escape(&url)
                        ));
                    }
                    continue;
                }
                out.push('<');
                out.push_str(&tag);
                for (name, value) in attrs {
                    let value = match name.as_str() {
                        "src" => absolute(value),
                        "href" => value.clone(),
                        _ => continue,
                    };
                    out.push_str(&format!(" {name}=\"{}\"", escape(&value)));
                }
                out.push('>');
                if !matches!(tag.as_str(), "br" | "hr" | "img") {
                    write(children, out);
                    out.push_str(&format!("</{tag}>"));
                }
            }
        }
    }
}

/// Links to Telegraph pages stay on this site.
fn link(href: &str) -> Option<String> {
    for origin in [
        "https://telegra.ph",
        "https://graph.org",
        "https://te.legra.ph",
        "http://telegra.ph",
        "http://graph.org",
        "http://te.legra.ph",
        "",
    ] {
        if let Some(path) = href.strip_prefix(origin)
            && let Some(path) = path.strip_prefix('/')
            && !path.starts_with('/')
            && !path.starts_with("file/")
        {
            return Some(format!("/telegraph/{path}"));
        }
    }
    if let Some(file) = href.strip_prefix("/file/") {
        return Some(format!("{ORIGIN}/file/{file}"));
    }
    (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
}

pub fn parse(json: &str) -> Parsed {
    let reply: Reply = match serde_json::from_str(json) {
        Ok(reply) => reply,
        Err(err) => return Parsed::Error(err.to_string()),
    };
    if !reply.ok {
        return match reply.error.as_deref() {
            Some("PAGE_NOT_FOUND") => Parsed::NotFound,
            other => Parsed::Error(other.unwrap_or("unknown error").to_string()),
        };
    }
    let Some(data) = reply.result else {
        return Parsed::Error("no result".to_string());
    };

    let mut html = String::from("<div id=\"telegraph-root\">");
    write(data.content.as_deref().unwrap_or_default(), &mut html);
    html.push_str("</div>");
    let doc = Html::parse_fragment(&html);
    let selector = Selector::parse("#telegraph-root").unwrap();
    let replace = |_: scraper::ElementRef| -> Option<String> { None };
    let body = doc
        .select(&selector)
        .next()
        .map(|root| {
            rich::sanitize(
                root,
                &Options {
                    link: &link,
                    skip_classes: &[],
                    keep_classes: &[],
                    replace: &replace,
                    id_prefix: "t-",
                    fold_images: false,
                },
            )
        })
        .unwrap_or_default();

    Parsed::Page(Page {
        title: data.title,
        author_name: data.author_name.filter(|name| !name.trim().is_empty()),
        author_url: data
            .author_url
            .filter(|url| url.starts_with("https://") || url.starts_with("http://")),
        views: data.views,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from a real api.telegra.ph answer (December 2026), plus a
    // Telegraph file and video as older pages have them.
    const PAGE: &str = r#"{"ok":true,"result":{"path":"Prueba-Pasted-Telegraph-12-08","url":"https://telegra.ph/Prueba-Pasted-Telegraph-12-08","title":"Prueba Pasted Telegraph","description":"","author_name":"Pasted","views":1,"content":[
{"tag":"p","children":["Párrafo con ",{"tag":"strong","children":["negrita"]},", ",{"tag":"em","children":["cursiva"]}," y un ",{"tag":"a","attrs":{"href":"https://example.com/enlace","target":"_blank"},"children":["enlace"]},"."]},
{"tag":"p","children":["Una URL suelta: https://example.org/suelto"]},
{"tag":"blockquote","children":["Una cita de prueba."]},
{"tag":"ul","children":[{"tag":"li","children":["Elemento uno"]},{"tag":"li","children":["Elemento dos"]}]},
{"tag":"p","children":[{"tag":"br"}]},
{"tag":"figure","children":[{"tag":"img","attrs":{"src":"https://static0.gamerantimages.com/wordpress/tomb-raider.jpg?q=49&w=480"}},{"tag":"figcaption","children":[""]}]},
{"tag":"figure","children":[{"tag":"iframe","attrs":{"src":"/embed/youtube?url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3DjNQXAC9IVRw","width":"640","height":"360","frameborder":"0","allowfullscreen":"true"}},{"tag":"figcaption","children":[""]}]},
{"tag":"figure","children":[{"tag":"img","attrs":{"src":"/file/abc123.jpg"}},{"tag":"figcaption","children":["A Telegraph file"]}]},
{"tag":"figure","children":[{"tag":"video","attrs":{"src":"/file/clip.mp4"}}]},
{"tag":"p","children":["Another page: ",{"tag":"a","attrs":{"href":"https://graph.org/Other-Page-01-01"},"children":["other"]}]},
{"tag":"script","children":["evil()"]},
{"tag":"p","attrs":{"onclick":"x()"},"children":["<b>not bold</b>"]}
]}}"#;

    #[test]
    fn page() {
        let Parsed::Page(page) = parse(PAGE) else {
            panic!("not a page");
        };
        assert_eq!(page.title, "Prueba Pasted Telegraph");
        assert_eq!(page.author_name.as_deref(), Some("Pasted"));
        assert_eq!(page.author_url, None);
        assert_eq!(page.views, Some(1));
        let body = &page.body;
        assert!(body.contains("<p>Párrafo con <strong>negrita</strong>, <em>cursiva</em> y un <a href=\"https://example.com/enlace\" rel=\"noopener noreferrer nofollow\">enlace</a>.</p>"), "{body}");
        assert!(body.contains("<blockquote>Una cita de prueba.</blockquote>"));
        assert!(body.contains("<ul><li>Elemento uno</li><li>Elemento dos</li></ul>"));
        assert!(
            body.contains("[external media: https://static0.gamerantimages.com"),
            "{body}"
        );
        assert!(body.contains(
            r#"<a href="https://www.youtube.com/watch?v=jNQXAC9IVRw" rel="noopener noreferrer nofollow">[embedded media: https://www.youtube.com/watch?v=jNQXAC9IVRw]</a>"#
        ), "{body}");
        assert!(
            body.contains(r#"<img src="/proxy?url=https%3A%2F%2Ftelegra.ph%2Ffile%2Fabc123.jpg""#),
            "{body}"
        );
        assert!(body.contains("<figcaption>A Telegraph file</figcaption>"));
        assert!(body.contains(r#"<video controls preload="none" src="/proxy?url=https%3A%2F%2Ftelegra.ph%2Ffile%2Fclip.mp4"></video>"#), "{body}");
        assert!(
            body.contains(r#"<a href="/telegraph/Other-Page-01-01">other</a>"#),
            "{body}"
        );
        assert!(
            body.contains("<p>&lt;b&gt;not bold&lt;/b&gt;</p>"),
            "{body}"
        );
        for bad in ["script", "evil", "onclick", "iframe", "target", "width"] {
            assert!(!body.contains(bad), "{bad} in {body}");
        }
    }

    #[test]
    fn not_found_and_errors() {
        assert_eq!(
            parse(r#"{"ok":false,"error":"PAGE_NOT_FOUND"}"#),
            Parsed::NotFound
        );
        assert_eq!(
            parse(r#"{"ok":false,"error":"FLOOD_WAIT_5"}"#),
            Parsed::Error("FLOOD_WAIT_5".to_string())
        );
        assert!(matches!(parse("<html>"), Parsed::Error(_)));
    }

    #[test]
    fn embeds_and_files() {
        assert_eq!(
            embedded("/embed/vimeo?url=https%3A%2F%2Fvimeo.com%2F1"),
            "https://vimeo.com/1"
        );
        assert_eq!(absolute("/file/x.jpg"), "https://telegra.ph/file/x.jpg");
        assert_eq!(absolute("https://a.example/x"), "https://a.example/x");
        assert_eq!(
            link("/Some-Page-01-01").as_deref(),
            Some("/telegraph/Some-Page-01-01")
        );
        assert_eq!(
            link("https://te.legra.ph/X").as_deref(),
            Some("/telegraph/X")
        );
        assert_eq!(
            link("/file/x.pdf").as_deref(),
            Some("https://telegra.ph/file/x.pdf")
        );
    }
}
