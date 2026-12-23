//! Reads rentry.co pages.

use std::sync::LazyLock;

use scraper::{ElementRef, Html, Selector};

use crate::web::rich::{self, Options, escape};

fn selector(css: &str) -> Selector {
    Selector::parse(css).unwrap()
}

static CONTENT: LazyLock<Selector> = LazyLock::new(|| selector("div.entry-text > article"));
static TITLE: LazyLock<Selector> = LazyLock::new(|| selector("title"));
static INFO: LazyLock<Selector> = LazyLock::new(|| selector("div.page-info p"));
static WARNING_BOX: LazyLock<Selector> = LazyLock::new(|| selector("div.warning-box"));
static WARNING_TYPES: LazyLock<Selector> = LazyLock::new(|| selector(".warning-type"));
static WARNING_TEXT: LazyLock<Selector> = LazyLock::new(|| selector(".warning-description"));
static CSRF: LazyLock<Selector> =
    LazyLock::new(|| selector("div.warning-box form input[name=csrfmiddlewaretoken]"));
static CODE: LazyLock<Selector> = LazyLock::new(|| selector("td.code pre"));
static PRE: LazyLock<Selector> = LazyLock::new(|| selector("pre"));

/// The text inside an element, with whitespace runs folded.
fn text(element: ElementRef) -> String {
    element
        .text()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    /// Short facts such as the publication date or the views.
    pub meta: Vec<String>,
    /// Safe HTML, rebuilt by [`rich::sanitize`].
    pub body: String,
}

#[derive(Debug, PartialEq)]
pub struct Warning {
    /// Kinds of content the author warns about ("Sensitive Content"...).
    pub kinds: Vec<String>,
    pub description: Option<String>,
    /// Token for rentry's "Continue" form.
    pub csrf: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Page {
    Entry(Entry),
    /// The author's content warning, shown by rentry before the entry.
    Warning(Warning),
    Other,
}

/// rentry's code blocks come as a table with line numbers and a copy
/// button: they are written as a plain block of code.
fn replace(element: ElementRef) -> Option<String> {
    if !element.value().classes().any(|c| c == "codeblock") {
        return None;
    }
    let code = element
        .select(&CODE)
        .next()
        .or_else(|| element.select(&PRE).last())
        .map(|pre| pre.text().collect::<String>())
        .unwrap_or_default();
    Some(format!(
        "<pre><code>{}</code></pre>",
        escape(code.trim_end_matches('\n'))
    ))
}

/// Links to rentry pages stay on this site.
fn link(href: &str) -> Option<String> {
    for origin in [
        "https://rentry.co",
        "https://rentry.org",
        "http://rentry.co",
        "http://rentry.org",
        "",
    ] {
        if let Some(path) = href.strip_prefix(origin)
            && let Some(path) = path.strip_prefix('/')
            && !path.starts_with('/')
        {
            return Some(format!("/rentry/{path}"));
        }
    }
    (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
}

pub fn parse(html: &str, folded_images: bool) -> Page {
    if rich::too_deep(html) {
        return Page::Other;
    }
    let doc = Html::parse_document(html);

    if let Some(content) = doc.select(&CONTENT).next() {
        let title = doc
            .select(&TITLE)
            .next()
            .map(text)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| "Untitled".to_string());
        let meta = doc
            .select(&INFO)
            .map(text)
            .filter(|fact| !fact.is_empty())
            .collect();
        let body = rich::sanitize(
            content,
            &Options {
                link: &link,
                skip_classes: &["headerlink", "foreground-container"],
                keep_classes: &[
                    "admonition",
                    "admonition-title",
                    "danger",
                    "greet",
                    "info",
                    "md-align",
                    "md-center",
                    "md-right",
                    "note",
                    "warning",
                ],
                replace: &replace,
                id_prefix: "r-",
                fold_images: folded_images,
            },
        );
        return Page::Entry(Entry { title, meta, body });
    }

    if let Some(warning) = doc.select(&WARNING_BOX).next() {
        return Page::Warning(Warning {
            kinds: warning.select(&WARNING_TYPES).map(text).collect(),
            description: warning
                .select(&WARNING_TEXT)
                .next()
                .map(text)
                .filter(|text| !text.is_empty()),
            csrf: doc
                .select(&CSRF)
                .next()
                .and_then(|input| input.value().attr("value"))
                .map(str::to_owned),
        });
    }
    Page::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from real rentry.co pages (December 2026).
    const ENTRY: &str = r##"<html><head><title>Prueba Pasted</title>
<script async src="https://www.googletagmanager.com/gtag/js?id=G-X"></script>
<link href="https://fonts.googleapis.com/css2?family=Comic+Neue" rel="stylesheet"></head><body>
<div class="entry-text">
  <section class="foreground-container"></section>
  <article>
    <div><h1 id="título-grande">Título grande<a class="headerlink" href="#t%C3%ADtulo-grande" title="Permanent link"> </a></h1>
<p>Texto con <strong>negrita</strong>, <del>tachado</del> y <code>código</code>.<br>
Un enlace: <a class="external" href="https://example.com/texto" rel="" target="_blank">ejemplo</a>
y otra entrada: <a href="/otra-entrada">otra</a>, <a href="https://rentry.org/tercera#x">tercera</a></p>
<div class="codeblock">
<div class="clipboard"><div class="clippy" tabindex="0" value="bloque de código
  con sangría"><div class="clippy-icon">⎗</div></div></div>
<table class="highlighttable"><tr><td class="linenos"><div class="linenodiv"><pre><span class="normal"><a href="#L-1-1">1</a></span>
<span class="normal"><a href="#L-1-2">2</a></span></pre></div></td><td class="code"><div class="highlight"><pre><span></span><span id="L-1-1"><a id="L-1-1" name="L-1-1"></a>bloque de código
</span><span id="L-1-2"><a id="L-1-2" name="L-1-2"></a>  con sangría
</span></pre></div>
</td></tr></table>
</div>
<p><img alt="imagen de prueba" referrerpolicy="same-origin" src="https://upload.wikimedia.org/wikipedia/commons/4/47/PNG_transparency_demonstration_1.png" style="" title="imagen de prueba"></p>
<div class="admonition note">
<p class="admonition-title">Nota de rentry</p>
<p>Texto dentro de la nota.</p>
</div>
<p><span class="md-align md-center">texto centrado</span></p></div>
  </article>
</div>
<div class="page-info float-right text-right pr-2 pr-sm-0">
  <p>
      Pub: 08 Dec 2026 17:39 <span class="d-none d-sm-inline">UTC</span><br>
  </p>
  <p>
  Views: 0
  </p>
</div></body></html>"##;

    const WARNING: &str = r#"<html><head><title>Prueba Pasted</title></head><body>
<div class="my-2 px-sm-4 warning-container"><article class="warning-inner-container">
<div class="warning-box">
  <h1 class="h3">Warning</h1>
  <div class="warning-types"><p class="warning-type">Sensitive Content</p></div>
  <p class="warning-description">
      Aviso de prueba para Pasted
  </p>
  <div class="warning-options">
    <form method="POST" action="">
    <input type="hidden" name="csrfmiddlewaretoken" value="tok123">
    <input type="checkbox" id="checkbox-blur" name="checkbox-blur" />
    <button type="submit" class="warning-button warning-first">Continue</button>
    </form>
    <a href="/" class="warning-button warning-second">Cancel</a>
  </div>
</div></article></div></body></html>"#;

    #[test]
    fn entry() {
        let Page::Entry(entry) = parse(ENTRY, false) else {
            panic!("not an entry");
        };
        assert_eq!(entry.title, "Prueba Pasted");
        assert_eq!(entry.meta, vec!["Pub: 08 Dec 2026 17:39 UTC", "Views: 0"]);
        let body = &entry.body;
        assert!(
            body.contains(r#"<h1 id="r-título-grande">Título grande</h1>"#),
            "{body}"
        );
        assert!(body.contains("<strong>negrita</strong>"));
        assert!(body.contains("<del>tachado</del>"));
        assert!(body.contains(
            r#"<a href="https://example.com/texto" rel="noopener noreferrer nofollow">ejemplo</a>"#
        ));
        assert!(
            body.contains(r#"<a href="/rentry/otra-entrada">otra</a>"#),
            "{body}"
        );
        assert!(
            body.contains(r#"<a href="/rentry/tercera#x">tercera</a>"#),
            "{body}"
        );
        assert!(
            body.contains("<pre><code>bloque de código\n  con sangría</code></pre>"),
            "{body}"
        );
        assert!(!body.contains("clippy") && !body.contains("linenos") && !body.contains("⎗"));
        assert!(
            body.contains(r#"<img src="/proxy?url=https%3A%2F%2Fupload.wikimedia.org"#),
            "{body}"
        );
        assert!(body.contains(r#"<div class="admonition note">"#));
        assert!(body.contains(r#"<p class="admonition-title">Nota de rentry</p>"#));
        assert!(body.contains(r#"<span class="md-align md-center">texto centrado</span>"#));
        for bad in [
            "googletagmanager",
            "fonts.googleapis",
            "target=",
            "style=",
            "referrerpolicy",
        ] {
            assert!(!body.contains(bad), "{bad}");
        }
    }

    #[test]
    fn folded_images() {
        let Page::Entry(entry) = parse(ENTRY, true) else {
            panic!("not an entry");
        };
        assert!(entry.body.contains("<details class=\"folded-media\">"));
    }

    #[test]
    fn warning() {
        assert_eq!(
            parse(WARNING, false),
            Page::Warning(Warning {
                kinds: vec!["Sensitive Content".to_string()],
                description: Some("Aviso de prueba para Pasted".to_string()),
                csrf: Some("tok123".to_string()),
            })
        );
    }

    #[test]
    fn anything_else() {
        assert_eq!(
            parse("<html><body><p>Maintenance</p></body></html>", false),
            Page::Other
        );
    }
}
