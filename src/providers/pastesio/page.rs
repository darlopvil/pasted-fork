//! Reads pastes from pastes.io's public API.

use chrono::DateTime;
use scraper::{Html, Selector};
use serde::Deserialize;

use crate::web::{
    paste,
    rich::{self, Options, escape},
};

#[derive(Deserialize)]
struct Reply {
    success: Option<Data>,
}

#[derive(Deserialize)]
struct Data {
    title: Option<String>,
    syntax: Option<String>,
    /// Milliseconds since the epoch; none for pastes that never expire.
    expire_time: Option<i64>,
    created_at: Option<i64>,
    views: Option<u64>,
    content: Option<String>,
    #[serde(default)]
    attachments: Vec<Attachment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment {
    name: Option<String>,
    size: Option<u64>,
    content_type: Option<String>,
    /// A signed address that works for an hour.
    url: Option<String>,
    download_url: Option<String>,
}

#[derive(Debug, PartialEq)]
pub struct Paste {
    pub title: String,
    pub meta: Vec<String>,
    /// Safe HTML: attachments, then the text.
    pub body: String,
}

/// Paths on pastes.io that aren't pastes.
const RESERVED: &[&str] = &[
    "api", "blog", "docs", "guides", "login", "pricing", "profile", "raw", "register", "search",
    "tools",
];

/// A pastes.io paste address, as a path on this site.
fn local_link(href: &str) -> Option<String> {
    let rest = href
        .strip_prefix("https://")
        .or_else(|| href.strip_prefix("http://"))?;
    let path = rest
        .strip_prefix("pastes.io/")
        .or_else(|| rest.strip_prefix("www.pastes.io/"))?;
    let slug = path.split(['?', '#']).next().unwrap_or_default();
    (super::valid_slug(slug) && !RESERVED.contains(&slug)).then(|| format!("/pastesio/{slug}"))
}

fn link(href: &str) -> Option<String> {
    local_link(href).or_else(|| {
        (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
    })
}

fn date(millis: Option<i64>) -> Option<String> {
    let date = DateTime::from_timestamp_millis(millis?)?;
    Some(date.format("%Y-%m-%d %H:%M UTC").to_string())
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// The text with its web addresses as links, as HTML for [`rich::sanitize`].
fn text_html(text: &str) -> String {
    let mut out = String::new();
    for span in paste::linkify(text) {
        match span.href {
            Some(href) => out.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                escape(&href),
                escape(&span.text)
            )),
            None => out.push_str(&escape(&span.text)),
        }
    }
    out
}

fn attachment_html(attachment: &Attachment) -> String {
    let name = attachment.name.as_deref().unwrap_or("attachment");
    let kind = attachment.content_type.as_deref().unwrap_or_default();
    match attachment.url.as_deref() {
        Some(url) if kind.starts_with("image/") => format!(
            "<figure><img src=\"{}\" alt=\"{}\"><figcaption>{}</figcaption></figure>",
            escape(url),
            escape(name),
            escape(name)
        ),
        Some(url) if kind.starts_with("video/") => format!(
            "<figure><video src=\"{}\"></video><figcaption>{}</figcaption></figure>",
            escape(url),
            escape(name)
        ),
        _ => {
            let Some(url) = attachment
                .download_url
                .as_deref()
                .or(attachment.url.as_deref())
            else {
                return String::new();
            };
            let label = match attachment.size {
                Some(bytes) => format!("{name}, {}", size(bytes)),
                None => name.to_string(),
            };
            format!(
                "<p><a href=\"{}\">[attachment: {}]</a></p>",
                escape(url),
                escape(&label)
            )
        }
    }
}

/// Reads an answer from the API, or `None` if it isn't a paste.
pub fn parse(json: &[u8]) -> Option<Paste> {
    let data = serde_json::from_slice::<Reply>(json).ok()?.success?;
    let mut html = String::from("<div id=\"pastesio-root\">");
    for attachment in &data.attachments {
        html.push_str(&attachment_html(attachment));
    }
    let content = data.content.unwrap_or_default();
    if !content.is_empty() {
        html.push_str("<pre><code>");
        html.push_str(&text_html(&content));
        html.push_str("</code></pre>");
    }
    html.push_str("</div>");
    let doc = Html::parse_fragment(&html);
    let replace = |_: scraper::ElementRef| -> Option<String> { None };
    let body = doc
        .select(&Selector::parse("#pastesio-root").unwrap())
        .next()
        .map(|root| {
            rich::sanitize(
                root,
                &Options {
                    link: &link,
                    skip_classes: &[],
                    keep_classes: &[],
                    replace: &replace,
                    id_prefix: "p-",
                    fold_images: false,
                },
            )
        })
        .unwrap_or_default();

    let mut meta = Vec::new();
    if let Some(syntax) = data.syntax.filter(|syntax| !syntax.trim().is_empty()) {
        meta.push(format!("Syntax: {}", syntax.trim()));
    }
    if let Some(created) = date(data.created_at) {
        meta.push(format!("Created: {created}"));
    }
    meta.push(match date(data.expire_time) {
        Some(expires) => format!("Expires: {expires}"),
        None => "Never expires".to_string(),
    });
    if let Some(views) = data.views {
        meta.push(format!("Views: {views}"));
    }
    let title = data
        .title
        .map(|title| title.trim().to_string())
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| "Untitled".to_string());
    Some(Paste { title, meta, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from real api.pastes.io answers (December 2026).
    const CODE: &str = r##"{"success":{"title":"Prueba Pasted Pastesio","slug":"bAwtxx3t","syntax":"python","expire_time":1799803654616,"status":2,"views":1,"extension":"py","created_at":1797125255152,"updated_at":1797125255152,"content":"# Prueba Pasted pastes.io\ndef saluda(nombre):\n    return f\"<b>Hola, {nombre}</b> & adiós\"\n\nprint(saluda(\"mundo\"))  # https://example.com/enlace\nñ á € 😀\n\tlínea con tabulador https://pastes.io/abcd1234 https://pastes.io/pricing","attachments":[],"url":"https://pastes.io/bAwtxx3t"}}"##;

    const ATTACHED: &str = r#"{"success":{"title":"","syntax":"markdown","expire_time":null,"views":3,"content":"","attachments":[
{"key":"/uploads/a.jpg","size":403317,"name":"poster <1>.jpg","contentType":"image/jpeg","url":"https://pastes-io-attachments.s3.us-west-004.backblazeb2.com/uploads/a.jpg?X-Amz-Expires=3600&X-Amz-Signature=abc","downloadUrl":"https://pastes-io-attachments.s3.us-west-004.backblazeb2.com/uploads/a.jpg?x=1"},
{"key":"/uploads/b.zip","size":2097152,"name":"b.zip","contentType":"application/zip","url":"https://pastes-io-attachments.s3.us-west-004.backblazeb2.com/uploads/b.zip?s=1","downloadUrl":"https://pastes-io-attachments.s3.us-west-004.backblazeb2.com/uploads/b.zip?d=1"}]}}"#;

    #[test]
    fn code() {
        let paste = parse(CODE.as_bytes()).expect("a paste");
        assert_eq!(paste.title, "Prueba Pasted Pastesio");
        assert_eq!(
            paste.meta,
            [
                "Syntax: python",
                "Created: 2026-12-13 01:27 UTC",
                "Expires: 2027-01-13 01:27 UTC",
                "Views: 1"
            ]
        );
        let body = &paste.body;
        assert!(
            body.starts_with("<pre><code># Prueba Pasted pastes.io\n"),
            "{body}"
        );
        assert!(
            body.contains("f&quot;&lt;b&gt;Hola, {nombre}&lt;/b&gt; &amp; adiós&quot;"),
            "{body}"
        );
        assert!(body.contains(r#"# <a href="https://example.com/enlace" rel="noopener noreferrer nofollow">https://example.com/enlace</a>"#), "{body}");
        assert!(body.contains("\tlínea con tabulador"));
        assert!(
            body.contains(r#"<a href="/pastesio/abcd1234">https://pastes.io/abcd1234</a>"#),
            "{body}"
        );
        assert!(
            body.contains(
                r#"<a href="https://pastes.io/pricing" rel="noopener noreferrer nofollow">"#
            ),
            "{body}"
        );
        assert!(body.ends_with("</code></pre>"));
    }

    #[test]
    fn attachments() {
        let paste = parse(ATTACHED.as_bytes()).expect("a paste");
        assert_eq!(paste.title, "Untitled");
        assert_eq!(
            paste.meta,
            ["Syntax: markdown", "Never expires", "Views: 3"]
        );
        let body = &paste.body;
        assert!(body.contains(r#"<figure><img src="/proxy?url=https%3A%2F%2Fpastes-io-attachments.s3.us-west-004.backblazeb2.com%2Fuploads%2Fa.jpg%3FX-Amz-Expires%3D3600%26X-Amz-Signature%3Dabc" alt="poster &lt;1&gt;.jpg" loading="lazy"><figcaption>poster &lt;1&gt;.jpg</figcaption></figure>"#), "{body}");
        assert!(body.contains(r#"<p><a href="https://pastes-io-attachments.s3.us-west-004.backblazeb2.com/uploads/b.zip?d=1" rel="noopener noreferrer nofollow">[attachment: b.zip, 2.0 MB]</a></p>"#), "{body}");
        assert!(!body.contains("<pre>"));
    }

    #[test]
    fn not_a_paste() {
        assert_eq!(parse(br#"{"message":"Paste not found or expired"}"#), None);
        assert_eq!(parse(b"<html>"), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(size(10), "10 B");
        assert_eq!(size(403317), "394 KB");
        assert_eq!(size(2097152), "2.0 MB");
    }
}
