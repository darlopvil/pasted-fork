//! Reads pastelink.net pages. Every page loads the Turnstile script, so the
//! protection is read from the `#entryform` form, never from what the page
//! mentions.

use std::sync::LazyLock;

use scraper::{Html, Selector};

use crate::web::{
    paste::{Line, lines_from},
    rich::too_deep,
};

fn selector(css: &str) -> Selector {
    Selector::parse(css).unwrap()
}

static ENTRY_FORM: LazyLock<Selector> = LazyLock::new(|| selector("form#entryform"));
static PASSWORD: LazyLock<Selector> =
    LazyLock::new(|| selector("form#entryform input[name=password]"));
static TURNSTILE: LazyLock<Selector> = LazyLock::new(|| selector("form#entryform .cf-turnstile"));
static BODY: LazyLock<Selector> = LazyLock::new(|| selector("#body-display"));
static TITLE: LazyLock<Selector> = LazyLock::new(|| selector("#title-display"));
static CREATED: LazyLock<Selector> = LazyLock::new(|| selector("p[title^='Created On']"));
static VIEWS: LazyLock<Selector> = LazyLock::new(|| selector("#viewcount"));

#[derive(Debug, PartialEq)]
pub struct Content {
    pub title: String,
    pub created: Option<String>,
    pub views: Option<String>,
    pub lines: Vec<Line>,
}

#[derive(Debug, PartialEq)]
pub enum Page {
    Paste(Content),
    /// Asks for the paste's password, with pastelink's error after a wrong one.
    Password(Option<String>),
    /// Needs a Cloudflare Turnstile captcha (skipped by logged-in accounts).
    Captcha,
    /// Only shown to logged-in accounts.
    Login,
    Other,
}

pub fn parse(html: &str) -> Page {
    if too_deep(html) {
        return Page::Other;
    }
    let doc = Html::parse_document(html);

    if let Some(form) = doc.select(&ENTRY_FORM).next() {
        if doc.select(&PASSWORD).next().is_some() {
            return Page::Password(wrong_password(html));
        }
        if doc.select(&TURNSTILE).next().is_some() {
            return Page::Captcha;
        }
        if form.text().collect::<String>().contains("logged in") {
            return Page::Login;
        }
        return Page::Other;
    }

    let Some(body) = doc.select(&BODY).next() else {
        return Page::Other;
    };
    let text = |selector: &Selector| {
        doc.select(selector)
            .next()
            .map(|element| element.text().collect::<String>().trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let created = doc
        .select(&CREATED)
        .next()
        .and_then(|p| p.value().attr("title"))
        .map(|title| title.trim_start_matches("Created On").trim().to_string());
    Page::Paste(Content {
        title: text(&TITLE).unwrap_or_else(|| "Untitled".to_string()),
        created,
        views: text(&VIEWS),
        lines: lines_from(body),
    })
}

/// pastelink's own message after a wrong password ("Incorrect password. This
/// is attempt N of 5"), shown as is: there are only five attempts.
fn wrong_password(html: &str) -> Option<String> {
    let start = html.find("Incorrect password")?;
    let rest = &html[start..];
    let end = rest.find('<').unwrap_or(rest.len());
    Some(rest[..end].trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::paste::Span;

    // Trimmed from real pastelink.net pages (December 2026).
    fn page(inner: &str) -> String {
        format!(
            r#"<html><head><title>Pastelink.net - Publish Hyperlinks</title>
            <script src="https://challenges.cloudflare.com/turnstile/v0/api.js"></script></head>
            <body>{inner}</body></html>"#
        )
    }

    const PUBLIC: &str = r#"
        <div class="title-container">
            <h2 id="title-display" class="font-control">conlinks</h2>
            <div id="info" class="info-bar">
                <div id="icons"><p class="icon-container"><div class="icon icon-public" title="This paste is public"></div></p></div>
                <span class="divider"></span>
                <p title="Created On 02 December 2026, 03:06:16 PM">02 December 2026</p>
                <span class="divider"></span>
                <p id="viewcount">Views: 4</p>
            </div>
        </div>
        <div id="body-display" class="body-display font-control font-control-body">
            <p><a href="https://a.example/1" target="_blank" rel="nofollow">https://a.example/1</a><br /><a href="https://b.example/2" target="_blank" rel="nofollow">https://b.example/2</a></p>
        </div>"#;

    fn link(url: &str) -> Vec<Span> {
        vec![Span {
            text: url.to_string(),
            href: Some(url.to_string()),
        }]
    }

    #[test]
    fn public_paste() {
        assert_eq!(
            parse(&page(PUBLIC)),
            Page::Paste(Content {
                title: "conlinks".to_string(),
                created: Some("02 December 2026, 03:06:16 PM".to_string()),
                views: Some("Views: 4".to_string()),
                lines: vec![link("https://a.example/1"), link("https://b.example/2")],
            })
        );
    }

    #[test]
    fn password_form() {
        let html = page(
            r#"<form id="entryform" class="entryform" action="0o9h1ema" method="post" >
            <input type="password" name="password" id="access-password" autocomplete="off">
            <p id="pclogin-empty" class="pwlogin-error none">Please enter a password</p>
            <input type="submit" name="submitbtn" value="Enter" id="entrysubmit" class="standard-button"></form>"#,
        );
        assert_eq!(parse(&html), Page::Password(None));
    }

    #[test]
    fn wrong_password_message_is_kept() {
        let html = page(
            r#"<form id="entryform" action="0o9h1ema" method="post">
            <p class="pwlogin-error">Incorrect password. This is attempt 1 of 5</p>
            <input type="password" name="password" id="access-password"></form>"#,
        );
        assert_eq!(
            parse(&html),
            Page::Password(Some(
                "Incorrect password. This is attempt 1 of 5".to_string()
            ))
        );
    }

    #[test]
    fn captcha_form() {
        let html = page(
            r#"<form id="entryform" class="entryform" action="gc3iqtf5" method="post" >
            <h3>Please complete this captcha before viewing this paste</h3>
            <div class="captcha-container"><div class="cf-turnstile g-recaptcha" data-sitekey="x"></div></div>
            <input type="submit" name="submitbtn" value="Enter" id="entrysubmit" class="standard-button"></form>"#,
        );
        assert_eq!(parse(&html), Page::Captcha);
    }

    #[test]
    fn login_form() {
        let html = page(
            r#"<form id="entryform" class="entryform" action="j822zclw" method="post" >
            <p>You must be logged in to a Pastelink account to view this paste.</p>
            <p><a href="/login">Log in here</a></p></form>"#,
        );
        assert_eq!(parse(&html), Page::Login);
    }

    #[test]
    fn anything_else() {
        assert_eq!(parse(&page("<p>Maintenance</p>")), Page::Other);
    }
}
