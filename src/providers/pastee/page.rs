//! Reads pastes from pastee.dev's API, which lists a paste's sections; their
//! text comes from each section's raw address.

use chrono::DateTime;
use scraper::{Html, Selector};
use serde::Deserialize;

use crate::web::{
    paste,
    rich::{self, Options, escape},
};

#[derive(Deserialize)]
struct Reply {
    paste: Option<Data>,
}

#[derive(Deserialize)]
pub struct Data {
    description: Option<String>,
    #[serde(default)]
    pub encrypted: bool,
    created_at: Option<String>,
    expires_at: Option<String>,
    views: Option<u64>,
    #[serde(default)]
    pub sections: Vec<Section>,
}

#[derive(Deserialize)]
pub struct Section {
    /// The section's number, which its raw address ends with.
    pub id: u32,
    name: Option<String>,
    syntax: Option<String>,
    size: Option<u64>,
}

/// Reads the API's answer about a paste, or `None` if it isn't one.
pub fn parse(json: &[u8]) -> Option<Data> {
    serde_json::from_slice::<Reply>(json).ok()?.paste
}

const HOSTS: &[&str] = &["pastee.dev", "www.pastee.dev", "paste.ee", "www.paste.ee"];

/// A pastee.dev or paste.ee paste address, as a path on this site.
fn local_link(href: &str) -> Option<String> {
    let rest = href
        .strip_prefix("https://")
        .or_else(|| href.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    if !HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
        return None;
    }
    let id = path
        .strip_prefix("p/")?
        .split(['?', '#'])
        .next()
        .unwrap_or_default();
    super::valid_id(id).then(|| format!("/pastee/{id}"))
}

fn link(href: &str) -> Option<String> {
    local_link(href).or_else(|| {
        (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
    })
}

fn date(text: Option<&str>) -> Option<String> {
    let date = DateTime::parse_from_rfc3339(text?).ok()?;
    Some(date.to_utc().format("%Y-%m-%d %H:%M UTC").to_string())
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

#[derive(Debug, PartialEq)]
pub struct Paste {
    pub title: String,
    pub meta: Vec<String>,
    /// Safe HTML: each section's name, then its text.
    pub body: String,
}

/// The paste, with the text of each of its sections, in order.
pub fn build(id: &str, data: &Data, texts: &[String]) -> Paste {
    let mut html = String::from("<div id=\"pastee-root\">");
    for (section, text) in data.sections.iter().zip(texts) {
        let name = section
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Section {}", section.id + 1));
        html.push_str(&format!("<h3>{}</h3>", escape(&name)));
        let facts: Vec<String> = [
            section.syntax.clone().filter(|syntax| !syntax.is_empty()),
            section.size.map(size),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !facts.is_empty() {
            html.push_str(&format!("<p>{}</p>", escape(&facts.join(" · "))));
        }
        html.push_str("<pre><code>");
        html.push_str(&text_html(text));
        html.push_str("</code></pre>");
    }
    html.push_str("</div>");
    let doc = Html::parse_fragment(&html);
    let replace = |_: scraper::ElementRef| -> Option<String> { None };
    let body = doc
        .select(&Selector::parse("#pastee-root").unwrap())
        .next()
        .map(|root| {
            rich::sanitize(
                root,
                &Options {
                    link: &link,
                    skip_classes: &[],
                    keep_classes: &[],
                    replace: &replace,
                    id_prefix: "e-",
                    fold_images: false,
                },
            )
        })
        .unwrap_or_default();

    let mut meta = Vec::new();
    if let Some(created) = date(data.created_at.as_deref()) {
        meta.push(format!("Created: {created}"));
    }
    meta.push(match date(data.expires_at.as_deref()) {
        Some(expires) => format!("Expires: {expires}"),
        None => "Never expires".to_string(),
    });
    if let Some(views) = data.views {
        meta.push(format!("Views: {views}"));
    }
    let title = data
        .description
        .as_deref()
        .map(str::trim)
        .filter(|description| !description.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Paste {id}"));
    Paste { title, meta, body }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A real api.pastee.dev answer (December 2026).
    const PASTE: &str = r#"{"paste":{"can_delete":false,"created_at":"2026-12-13T01:55:42+00:00","description":"","encrypted":false,"expires_at":"2027-01-12T01:55:42+00:00","id":"WVh8PP1R","owner":null,"sections":[{"download":"https://pastee.dev/d/WVh8PP1R/0","embed":"https://pastee.dev/e/WVh8PP1R/0","id":0,"name":"Prueba Pasted Pastee","size":109,"syntax":"python","url":"https://pastee.dev/r/WVh8PP1R/0"},{"download":"https://pastee.dev/d/WVh8PP1R/1","embed":"https://pastee.dev/e/WVh8PP1R/1","id":1,"name":"notas","size":55,"syntax":"text","url":"https://pastee.dev/r/WVh8PP1R/1"}],"views":4},"success":true}"#;

    #[test]
    fn paste_with_sections() {
        let data = parse(PASTE.as_bytes()).expect("a paste");
        assert!(!data.encrypted);
        assert_eq!(
            data.sections.iter().map(|s| s.id).collect::<Vec<_>>(),
            [0, 1]
        );
        let texts = [
            "def saluda(nombre):\n    return f\"<b>Hola, {nombre}</b> & adiós\"  # https://example.com/enlace\nñ á € 😀\n".to_string(),
            "Segunda sección. Otro enlace: https://example.org/otro https://paste.ee/p/AbC123\n".to_string(),
        ];
        let paste = build("WVh8PP1R", &data, &texts);
        assert_eq!(paste.title, "Paste WVh8PP1R");
        assert_eq!(
            paste.meta,
            [
                "Created: 2026-12-13 01:55 UTC",
                "Expires: 2027-01-12 01:55 UTC",
                "Views: 4"
            ]
        );
        let body = &paste.body;
        assert!(
            body.starts_with(
                "<h3>Prueba Pasted Pastee</h3><p>python · 109 B</p><pre><code>def saluda"
            ),
            "{body}"
        );
        assert!(
            body.contains("f&quot;&lt;b&gt;Hola, {nombre}&lt;/b&gt; &amp; adiós&quot;"),
            "{body}"
        );
        assert!(body.contains(r#"<a href="https://example.com/enlace" rel="noopener noreferrer nofollow">https://example.com/enlace</a>"#), "{body}");
        assert!(body.contains("<h3>notas</h3><p>text · 55 B</p>"), "{body}");
        assert!(
            body.contains(r#"<a href="/pastee/AbC123">https://paste.ee/p/AbC123</a>"#),
            "{body}"
        );
    }

    #[test]
    fn encrypted_and_missing() {
        let data = parse(
            br#"{"paste":{"encrypted":true,"description":"x","sections":[]},"success":true}"#,
        )
        .unwrap();
        assert!(data.encrypted);
        assert!(parse(br#"{"message":"Paste not found.","success":false}"#).is_none());
        assert!(parse(b"404 page not found\n").is_none());
    }

    #[test]
    fn untitled_sections_and_description() {
        let data = parse(br#"{"paste":{"description":" Mi paste ","expires_at":null,"sections":[{"id":0,"name":""}]}}"#).unwrap();
        let paste = build("x", &data, &["hola".to_string()]);
        assert_eq!(paste.title, "Mi paste");
        assert_eq!(paste.meta, ["Never expires"]);
        assert_eq!(paste.body, "<h3>Section 1</h3><pre><code>hola</code></pre>");
    }
}
