//! Reads controlc.com pages.

use std::sync::LazyLock;

use scraper::{Html, Selector};

use crate::web::paste::{Line, lines_from_preformatted};

fn selector(css: &str) -> Selector {
    Selector::parse(css).unwrap()
}

static CONTENT: LazyLock<Selector> = LazyLock::new(|| selector("div.paste-content"));
static TITLE: LazyLock<Selector> = LazyLock::new(|| selector(".container-head h2"));
static COUNTS: LazyLock<Selector> =
    LazyLock::new(|| selector(".container-head .media-meta-left b"));
static CREATED: LazyLock<Selector> = LazyLock::new(|| selector("[data-local-ts]"));
static EXPIRES: LazyLock<Selector> = LazyLock::new(|| selector("[data-expires-at]"));
static PASSWORD: LazyLock<Selector> =
    LazyLock::new(|| selector("form[method=POST] input[name=password]"));

#[derive(Debug, PartialEq)]
pub struct Content {
    pub title: String,
    pub views: Option<String>,
    pub chars: Option<String>,
    /// Unix timestamps.
    pub created: Option<i64>,
    pub expires: Option<i64>,
    pub lines: Vec<Line>,
}

#[derive(Debug, PartialEq)]
pub enum Page {
    Paste(Content),
    /// Asks for a password, together with a Turnstile captcha.
    Password,
    /// The paste page without its content, as controlc served guests before
    /// loading the content with a script after a Turnstile captcha.
    Hidden,
}

pub fn parse(html: &str) -> Page {
    let doc = Html::parse_document(html);

    let Some(content) = doc.select(&CONTENT).next() else {
        return if doc.select(&PASSWORD).next().is_some() {
            Page::Password
        } else {
            Page::Hidden
        };
    };

    let text = |selector: &Selector| {
        doc.select(selector)
            .next()
            .map(|element| element.text().collect::<String>().trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let timestamp = |selector: &Selector, attr: &str| {
        doc.select(selector)
            .next()
            .and_then(|element| element.value().attr(attr))
            .and_then(|value| value.trim().parse().ok())
    };
    let mut counts = doc
        .select(&COUNTS)
        .map(|b| b.text().collect::<String>().trim().to_string());
    Page::Paste(Content {
        title: text(&TITLE).unwrap_or_else(|| "Untitled".to_string()),
        views: counts.next(),
        chars: counts.next(),
        created: timestamp(&CREATED, "data-local-ts"),
        expires: timestamp(&EXPIRES, "data-expires-at"),
        lines: lines_from_preformatted(content),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::paste::Span;

    // Trimmed from real controlc.com pages (December 2026).
    const PUBLIC: &str = r#"<html><head><title>ControlC Pastebin - zjb691i6 - pruebaPublica</title>
<script src="https://challenges.cloudflare.com/turnstile/v0/api.js" async defer></script></head><body>
<section class="container">
  <div class="container-head">
    <div>
      <h2>pruebaPublica</h2>
      <div class="media-meta media-meta-left">
      <div>Views: <b>4</b><span class="mm-gap"></span>Total Chars: <b>221</b></div>
    </div>
    </div>
    <div class="media-meta">
      <div>Created: <span data-local-ts="1796484093">12/5/26 10:21:33AM ET</span></div>
      <div>Self Destructs: <span class="media-countdown" data-expires-at="1796656893">In 47hrs</span></div>
    </div>
  </div>
  <div class="container-body flush">
    <div class="paste-content" tabindex="0">Line one.<br><div class="code-block">a   b<br>  c</div></div>
  </div>
  <div class="container-foot"><span class="media-meta media-meta-left" data-paste-stats>221 chars, 18 words, 8 lines</span></div>
</section></body></html>"#;

    fn text(t: &str) -> Vec<Span> {
        vec![Span {
            text: t.to_string(),
            href: None,
        }]
    }

    #[test]
    fn public_paste() {
        assert_eq!(
            parse(PUBLIC),
            Page::Paste(Content {
                title: "pruebaPublica".to_string(),
                views: Some("4".to_string()),
                chars: Some("221".to_string()),
                created: Some(1796484093),
                expires: Some(1796656893),
                lines: vec![text("Line one."), text("a   b"), text("  c")],
            })
        );
    }

    #[test]
    fn password_form() {
        let html = r#"<html><body><h1>Password required</h1>
<form method="POST" action="/iccmqows" autocomplete="off">
    <div class="container-body">
      <div class="field"><label for="pw">Password</label>
        <input id="pw" type="text" name="password" required class="input password-masked" autocomplete="off"></div>
      <div class="cf-turnstile" data-sitekey="x"></div>
    </div>
    <button type="submit" class="btn">View paste</button>
</form></body></html>"#;
        assert_eq!(parse(html), Page::Password);
    }

    #[test]
    fn page_without_content_is_hidden() {
        let html = r#"<html><body><form method="POST" action="/auth/logout"><button>Sign out</button></form>
<section class="container"><div class="container-head"><h2>pruebaPublica</h2></div>
<div class="container-body"><div id="turnstile-gate"></div></div></section></body></html>"#;
        assert_eq!(parse(html), Page::Hidden);
    }
}
