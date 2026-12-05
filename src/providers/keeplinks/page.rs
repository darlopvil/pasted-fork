//! Reads keeplinks.org pages. Every page loads the Turnstile, hCaptcha and
//! reCAPTCHA scripts, so the protection is read from the `frmprotect` form
//! fields, never from what the page mentions.

use std::sync::LazyLock;

use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};

static TITLE: LazyLock<Selector> = LazyLock::new(|| Selector::parse("title").unwrap());
// The current list (December 2026) and the one before it, in case it's back.
static LINKS: LazyLock<Selector> =
    LazyLock::new(|| Selector::parse("div.lcf-l > a, a.selecttext.live").unwrap());

/// Captchas a visitor can solve here, without JavaScript.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum Captcha {
    Basic,
    Cool,
    Simple,
}

impl Captcha {
    /// The captcha a protection form asks for, if any and if supported.
    pub fn of(form: &FormState) -> Option<Self> {
        if form.hiddencaptcha != "1" {
            return None;
        }
        match form.captchatype.as_str() {
            "Basic" => Some(Self::Basic),
            "Cool" => Some(Self::Cool),
            "Simple" => Some(Self::Simple),
            _ => None,
        }
    }

    /// Form field keeplinks expects the answer in.
    pub fn field(self) -> &'static str {
        match self {
            Self::Basic => "ct_captcha",
            Self::Cool => "captcha_cool",
            Self::Simple => "norobot",
        }
    }

    /// Path of the captcha image on keeplinks.org.
    pub fn image_path(self) -> &'static str {
        match self {
            Self::Basic => "/basiccaptcha/securimage_show.php",
            Self::Cool => "/coolcaptcha/captcha.php",
            Self::Simple => "/simplecaptcha/captcha.php",
        }
    }
}

/// Hidden fields of the protection form, sent back as served.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct FormState {
    pub captchatype: String,
    pub hiddencaptcha: String,
    pub hiddenpwd: String,
}

impl FormState {
    pub fn has_password(&self) -> bool {
        !self.hiddenpwd.is_empty()
    }
}

#[derive(Debug, PartialEq)]
pub enum Page {
    /// The link doesn't exist (anymore).
    Gone,
    /// The protected links, unlocked.
    Links(Vec<String>),
    /// Needs a captcha answer, a password, or both.
    Protected(FormState),
    /// Protected by a captcha that needs JavaScript, named as keeplinks names it.
    Unsupported(String),
    /// Anything else, such as the "Click To Proceed" page.
    Other,
}

pub fn parse(html: &str) -> Page {
    let doc = Html::parse_document(html);

    let title = doc
        .select(&TITLE)
        .next()
        .map(|title| title.text().collect::<String>());
    if title.is_some_and(|title| title.contains("This link does not exist")) {
        return Page::Gone;
    }

    // Only web links: anything else (javascript:, data:...) is dropped.
    let links: Vec<String> = doc
        .select(&LINKS)
        .filter_map(|link| link.value().attr("href"))
        .map(str::trim)
        .filter(|href| href.starts_with("https://") || href.starts_with("http://"))
        .map(str::to_owned)
        .collect();
    if !links.is_empty() {
        return Page::Links(links);
    }

    let Some(hiddencaptcha) = form_field(&doc, "hiddencaptcha") else {
        return Page::Other;
    };
    let form = FormState {
        captchatype: form_field(&doc, "captchatype").unwrap_or_default(),
        hiddencaptcha,
        hiddenpwd: form_field(&doc, "hiddenpwd").unwrap_or_default(),
    };
    let wants_captcha = form.hiddencaptcha == "1";
    if wants_captcha && Captcha::of(&form).is_none() {
        return Page::Unsupported(form.captchatype);
    }
    if !wants_captcha && !form.has_password() {
        return Page::Other;
    }
    Page::Protected(form)
}

/// Whether keeplinks rejected the password.
pub fn wrong_password(html: &str) -> bool {
    html.contains("Wrong Password")
}

fn form_field(doc: &Html, id: &str) -> Option<String> {
    let selector = Selector::parse(&format!("form#frmprotect input#{id}")).ok()?;
    doc.select(&selector)
        .next()
        .and_then(|input| input.value().attr("value"))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from real keeplinks.org pages (December 2026).
    fn page(title: &str, form: &str, rest: &str) -> String {
        format!(
            r#"<html><head><title>{title}</title>
            <script src="https://challenges.cloudflare.com/turnstile/v0/api.js"></script>
            <script src="https://js.hcaptcha.com/1/api.js"></script></head><body>
            <form name="frmlogin" id="frmlogin" method="post" action="https://www.keeplinks.org/login">
            <input type="hidden" name="hiddenaction" id="hiddenaction" value="Login" /></form>
            {form}{rest}</body></html>"#
        )
    }

    fn form(captchatype: &str, hiddencaptcha: &str, hiddenpwd: &str, inner: &str) -> String {
        format!(
            r#"<form name="frmprotect" id="frmprotect" method="post" action="https://www.keeplinks.org/p15/x">
            <input type="hidden" name="myhiddenpwd" id="myhiddenpwd" />
            <input type="hidden" name="kl_ab" id="kl_ab" value="0" />
            <input type="hidden" name="hiddenaction" id="hiddenaction" value="Q2hlY2tJbmZv"/>
            <input type="hidden" name="captchatype" id="captchatype" value="{captchatype}" />
            <input type="hidden" name="hiddencaptcha" id="hiddencaptcha" value="{hiddencaptcha}" />
            <input type="hidden" name="hiddenpwd" id="hiddenpwd" value="{hiddenpwd}" />
            {inner}</form>"#
        )
    }

    const PURL: &str = r#"<a href="https://www.keeplinks.org/p15/x" class="selecttext purl">https://www.keeplinks.org/p15/x</a>"#;

    fn protected(captchatype: &str, hiddencaptcha: &str, hiddenpwd: &str) -> FormState {
        FormState {
            captchatype: captchatype.to_string(),
            hiddencaptcha: hiddencaptcha.to_string(),
            hiddenpwd: hiddenpwd.to_string(),
        }
    }

    #[test]
    fn missing_link_is_gone() {
        let html = page(
            "This link does not exist. - keeplinks.org",
            &form("", "", "", ""),
            "",
        );
        assert_eq!(parse(&html), Page::Gone);
    }

    #[test]
    fn unprotected_link_lists_only_web_links() {
        let html = page(
            "Your Protected Links - keeplinks.org",
            &form("Simple", "0", "", ""),
            &format!(
                r#"{PURL}{PURL}
                <a href="https://example.com" target="_blank" class="selecttext live">https://example.com</a>
                <a href="javascript:alert(1)" class="selecttext live">x</a>"#
            ),
        );
        assert_eq!(
            parse(&html),
            Page::Links(vec!["https://example.com".to_string()])
        );
    }

    #[test]
    fn current_links_list() {
        let html = page(
            "Your Protected Links - keeplinks.org",
            &form("Simple", "0", "", ""),
            r#"<a href="https://ddownload.com/free1.html" target="_blank"><img id="pgb" alt="Download"/></a>
            <div class="lcf-lb">
            <div class="lcf-l"><span class="lcf-n">1.</span><a href="https://example.com" target="_blank" rel="nofollow noopener">https://example.com</a></div><button type="button" class="lcf-cp">Copy</button>
            <div class="lcf-l"><span class="lcf-n">2.</span><a href="https://example.org/b" target="_blank" rel="nofollow noopener">https://example.org/b</a></div>
            <div class="lcf-l"><span class="lcf-n">3.</span><a href="javascript:x()">x</a></div>
            </div>"#,
        );
        assert_eq!(
            parse(&html),
            Page::Links(vec![
                "https://example.com".to_string(),
                "https://example.org/b".to_string(),
            ])
        );
    }

    #[test]
    fn password_only() {
        let html = page(
            "Your Protected Links - keeplinks.org",
            &form(
                "Simple",
                "0",
                "16d7a4fca7442dda3ad93c9a726597e4",
                r#"<input type="password" name="password" id="password" />"#,
            ),
            PURL,
        );
        let expected = protected("Simple", "0", "16d7a4fca7442dda3ad93c9a726597e4");
        assert_eq!(Captcha::of(&expected), None);
        assert!(expected.has_password());
        assert_eq!(parse(&html), Page::Protected(expected));
    }

    #[test]
    fn each_supported_captcha() {
        for (kind, expected) in [
            ("Simple", Captcha::Simple),
            ("Cool", Captcha::Cool),
            ("Basic", Captcha::Basic),
        ] {
            let html = page(
                "Your Protected Links - keeplinks.org",
                &form(kind, "1", "", ""),
                PURL,
            );
            let state = protected(kind, "1", "");
            assert_eq!(parse(&html), Page::Protected(state.clone()));
            assert_eq!(Captcha::of(&state), Some(expected));
            assert!(!state.has_password());
        }
    }

    #[test]
    fn captcha_and_password_together() {
        let html = page(
            "Your Protected Links - keeplinks.org",
            &form("Cool", "1", "abc", ""),
            PURL,
        );
        let state = protected("Cool", "1", "abc");
        assert_eq!(parse(&html), Page::Protected(state.clone()));
        assert_eq!(Captcha::of(&state), Some(Captcha::Cool));
        assert!(state.has_password());
    }

    #[test]
    fn javascript_captchas_are_unsupported() {
        let html = page(
            "Your Protected Links - keeplinks.org",
            &form("Turnstile", "1", "", ""),
            PURL,
        );
        assert_eq!(parse(&html), Page::Unsupported("Turnstile".to_string()));
    }

    #[test]
    fn click_to_proceed_page_is_other() {
        let html = page("Your Protected Links - keeplinks.org", "", PURL);
        assert_eq!(parse(&html), Page::Other);
    }

    #[test]
    fn detects_wrong_password() {
        assert!(wrong_password(
            "<p>Wrong Password. (Submit with Correct Password)</p>"
        ));
        assert!(!wrong_password("<p>Your Protected Links</p>"));
    }
}
