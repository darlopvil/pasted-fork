//! Reads JustPaste articles: their HTML, and the state JustPaste keeps in
//! `window.barOptions` for its own scripts.

use chrono::DateTime;
use scraper::{ElementRef, Html, Selector};
use serde::Deserialize;
use serde_json::Value;

use crate::web::{
    media,
    rich::{self, Options, escape, percent_decode},
};

/// Hosts that serve JustPaste articles.
const HOSTS: &[&str] = &["justpaste.it", "www.justpaste.it"];

/// What JustPaste tells its own scripts about an article. Most flags are
/// `null` when they don't apply.
#[derive(Deserialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub is_expired: Option<bool>,
    pub is_in_trash: Option<bool>,
    pub expire_after_read: Option<bool>,
    pub is_captcha_required: Option<bool>,
    pub is_password_protected: Option<bool>,
    pub created_text: Option<String>,
    pub modified_text: Option<String>,
    /// A number as text, or nothing when the author hides it.
    pub views_text: Option<Value>,
    /// Whether the author shows their name.
    pub display_ownership: Option<bool>,
    pub premium_user_data: Option<Owner>,
    /// The secret of a private article's link, which its API needs too.
    pub link_sharing_secret: Option<String>,
}

#[derive(Deserialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Owner {
    pub user_name: Option<String>,
    /// The author's profile, as a path on JustPaste.
    pub user_link: Option<String>,
}

#[derive(Deserialize)]
struct ArticleRef {
    id: u64,
}

#[derive(Debug, PartialEq)]
pub struct Article {
    /// JustPaste's numeric id, for its API.
    pub id: Option<u64>,
    pub title: String,
    pub state: State,
    /// Safe HTML, when JustPaste sends the content with the page.
    pub body: Option<String>,
}

/// Reads the JSON value assigned to `window.{name}` in the page's scripts.
fn assigned<T: for<'de> Deserialize<'de>>(html: &str, name: &str) -> Option<T> {
    let start = html.find(&format!("window.{name} = "))? + name.len() + 10;
    serde_json::Deserializer::from_str(&html[start..])
        .into_iter::<T>()
        .next()?
        .ok()
}

/// Reads an article page, or `None` if it isn't one.
pub fn parse(html: &str) -> Option<Article> {
    if rich::too_deep(html) {
        return None;
    }
    let state: State = assigned(html, "barOptions")?;
    let id = assigned::<ArticleRef>(html, "article").map(|article| article.id);
    let doc = Html::parse_document(html);
    let title = doc
        .select(&Selector::parse("title").unwrap())
        .next()
        .map(|title| title.text().collect::<String>())
        .unwrap_or_default();
    let title = title.trim();
    let title = title.strip_suffix(" - JustPaste.it").unwrap_or(title);
    let body = doc
        .select(&Selector::parse("#articleContent").unwrap())
        .next()
        .map(clean);
    Some(Article {
        id,
        title: title.to_string(),
        state,
        body,
    })
}

/// Article HTML as JustPaste's API sends it, rebuilt as safe HTML.
pub fn clean_fragment(html: &str) -> String {
    if rich::too_deep(html) {
        return String::new();
    }
    let doc = Html::parse_fragment(&format!("<div id=\"justpaste-root\">{html}</div>"));
    doc.select(&Selector::parse("#justpaste-root").unwrap())
        .next()
        .map(clean)
        .unwrap_or_default()
}

fn clean(root: ElementRef) -> String {
    rich::sanitize(
        root,
        &Options {
            link: &link,
            skip_classes: &[],
            keep_classes: &[],
            replace: &replace,
            id_prefix: "j-",
            fold_images: false,
        },
    )
}

/// Embedded videos need JavaScript and load third parties: a link instead.
fn replace(element: ElementRef) -> Option<String> {
    if !element
        .value()
        .classes()
        .any(|class| class == "youTubePlayer")
    {
        return None;
    }
    let url = element.value().attr("data-player-url")?.trim();
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    Some(format!(
        "<p><a href=\"{0}\" rel=\"noopener noreferrer nofollow\">[embedded media: {0}]</a></p>",
        escape(url)
    ))
}

/// The article an address on JustPaste points to, as its path there: `{path}`,
/// or `ls/{path}/{secret}` for a private article's link.
pub fn article_key(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    if !HOSTS.contains(&host.to_ascii_lowercase().as_str()) {
        return None;
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    super::valid_key(path).then(|| path.to_string())
}

/// How many `/redirect/` links may be inside one another.
const MAX_REDIRECTS: usize = 3;

/// What follows `/redirect/` in a link JustPaste wrapped: `{article}/{target}`.
fn redirect_target(href: &str) -> Option<&str> {
    HOSTS.iter().find_map(|host| {
        ["https://", "http://"].iter().find_map(|scheme| {
            href.strip_prefix(scheme)?
                .strip_prefix(host)?
                .strip_prefix("/redirect/")
        })
    })
}

/// Links to JustPaste articles stay on this site; the ones it wraps in its
/// `/redirect/` go straight to their target; full-size images go through
/// the media proxy.
fn link(href: &str) -> Option<String> {
    let mut href = if href.starts_with('/') && !href.starts_with("//") {
        format!("https://justpaste.it{href}")
    } else {
        href.to_string()
    };
    let mut unwrapped = 0;
    while let Some(rest) = redirect_target(&href) {
        let target = percent_decode(rest.split_once('/')?.1);
        let web = target.starts_with("https://") || target.starts_with("http://");
        unwrapped += 1;
        if !web || unwrapped > MAX_REDIRECTS {
            return None;
        }
        href = target;
    }
    let href = href.as_str();
    if let Some(key) = article_key(href) {
        return Some(format!("/justpaste/{key}"));
    }
    for scheme in ["https://", "http://"] {
        if let Some(code) = href.strip_prefix(&format!("{scheme}jpst.it/"))
            && super::valid_code(code)
        {
            return Some(format!("/jpst/{code}"));
        }
    }
    if let Some(proxied) = media::proxied(href) {
        return Some(proxied);
    }
    (href.starts_with("https://") || href.starts_with("http://")).then(|| href.to_string())
}

fn date(text: &Option<String>) -> Option<String> {
    let date = DateTime::parse_from_rfc3339(text.as_deref()?).ok()?;
    Some(date.to_utc().format("%Y-%m-%d %H:%M UTC").to_string())
}

/// The author, when they show their name.
pub fn author(state: &State) -> Option<(String, Option<String>)> {
    if state.display_ownership != Some(true) {
        return None;
    }
    let owner = state.premium_user_data.as_ref()?;
    let name = owner.user_name.as_deref()?.trim();
    if name.is_empty() {
        return None;
    }
    let url = owner
        .user_link
        .as_deref()
        .filter(|link| link.starts_with("/u/"))
        .map(|link| format!("https://justpaste.it{link}"));
    Some((name.to_string(), url))
}

/// Short facts about the article: dates and views.
pub fn meta(state: &State) -> Vec<String> {
    let mut meta = Vec::new();
    let created = date(&state.created_text);
    if let Some(created) = &created {
        meta.push(format!("Created: {created}"));
    }
    if let Some(modified) = date(&state.modified_text)
        && Some(&modified) != created.as_ref()
    {
        meta.push(format!("Edited: {modified}"));
    }
    let views = match &state.views_text {
        Some(Value::String(views)) if !views.trim().is_empty() => Some(views.trim().to_string()),
        Some(Value::Number(views)) => Some(views.to_string()),
        _ => None,
    };
    if let Some(views) = views {
        meta.push(format!("Views: {views}"));
    }
    meta
}

#[cfg(test)]
mod tests {
    use super::*;

    // Trimmed from a real article page (December 2026).
    const PAGE: &str = r#"<html><head><title>Prueba Pasted JustPaste - JustPaste.it</title></head><body>
<script>
      window.article = {"id":89761722,"url":"https:\/\/justpaste.it\/gc4kc","shortUrl":"https:\/\/jpst.it\/5mquW"};
      window.viewKey = 'k-@#';
      window.barOptions = {"isLoggedIn":false,"isPasswordProtected":false,"isCaptchaRequired":null,"isCaptchaEntered":false,"captchaSettings":null,"visibilityLevel":"hidden","isExpired":false,"expireAfterRead":false,"createdText":"2026-12-10T16:36:21+00:00","modifiedText":"2026-12-10T16:41:50+00:00","isInTrash":false,"viewsText":"3","apiShowArticleDynamicUrl":"\/api\/v1\/article-dynamic"};
</script>
<div id="articleContent"><p><a target="_blank" rel="nofollow" href="https://jpcdn.it/img/5d97fbb9d06b65cf57393c5c2af385ea.jpg"><img src="https://jpcdn.it/img/small/5d97fbb9d06b65cf57393c5c2af385ea.jpg" border="0" alt="poster.jpg" style="display: block;" /></a></p>
<h2>Sección</h2>
<p>Un párrafo con <strong>negrita</strong> y un <a href="https://justpaste.it/redirect/gc4kc/https%3A%2F%2Fexample.com%2Fenlace%3Fa%3D1%26b%3D2">enlace</a>.</p>
<p>Otro paste: <a href="https://justpaste.it/prueba-pasted-1210">prueba B</a></p>
<table><tbody><tr><th>Columna 1</th></tr><tr><td>a</td></tr></tbody></table>
<pre>fn main() {
    println!("hola &lt;mundo&gt;");
}</pre>
<p><img src="https://jpcdn.it/img/db9dc8c2650f57361fa27f228e5e5f76.jpg" alt="Ejemplo"></p>
<div class="youTubePlayer" data-player-url="https://www.youtube.com/watch?v=jNQXAC9IVRw"><a href="https://www.youtube.com/watch?v=jNQXAC9IVRw">video</a></div>
<p style="color:red" onclick="alert(1)">Texto rojo con onclick</p>
</div></body></html>"#;

    #[test]
    fn redirects_inside_redirects_are_limited() {
        let wrapped = |times: usize| {
            format!(
                "{}https://example.com/",
                "https://justpaste.it/redirect/a/".repeat(times)
            )
        };
        assert_eq!(link(&wrapped(1)).as_deref(), Some("https://example.com/"));
        assert_eq!(link(&wrapped(3)).as_deref(), Some("https://example.com/"));
        assert_eq!(link(&wrapped(4)), None);
        assert_eq!(link(&wrapped(50_000)), None);
    }

    #[test]
    fn article() {
        let article = parse(PAGE).expect("an article");
        assert_eq!(article.id, Some(89761722));
        assert_eq!(article.title, "Prueba Pasted JustPaste");
        assert_eq!(article.state.is_captcha_required, None);
        assert_eq!(article.state.expire_after_read, Some(false));
        assert_eq!(author(&article.state), None);
        assert_eq!(
            meta(&article.state),
            [
                "Created: 2026-12-10 16:36 UTC",
                "Edited: 2026-12-10 16:41 UTC",
                "Views: 3"
            ]
        );
        let body = article.body.expect("content in the page");
        assert!(body.contains(r#"<a href="/proxy?url=https%3A%2F%2Fjpcdn.it%2Fimg%2F5d97fbb9d06b65cf57393c5c2af385ea.jpg"><img src="/proxy?url=https%3A%2F%2Fjpcdn.it%2Fimg%2Fsmall%2F5d97fbb9d06b65cf57393c5c2af385ea.jpg" alt="poster.jpg" loading="lazy"></a>"#), "{body}");
        assert!(body.contains(r#"<a href="https://example.com/enlace?a=1&amp;b=2" rel="noopener noreferrer nofollow">enlace</a>"#), "{body}");
        assert!(
            body.contains(r#"<a href="/justpaste/prueba-pasted-1210">prueba B</a>"#),
            "{body}"
        );
        assert!(body.contains("<th>Columna 1</th>"));
        assert!(body.contains("hola &lt;mundo&gt;"));
        assert!(
            body.contains("[embedded media: https://www.youtube.com/watch?v=jNQXAC9IVRw]"),
            "{body}"
        );
        assert!(body.contains("<p>Texto rojo con onclick</p>"), "{body}");
        for bad in ["style=", "onclick=", "target=", "border=", "redirect"] {
            assert!(!body.contains(bad), "{bad} in {body}");
        }
    }

    #[test]
    fn states() {
        let page = |options: &str| {
            format!(
                "<title>X - JustPaste.it</title><script>window.barOptions = {options};</script>"
            )
        };
        let expired = parse(&page(r#"{"isExpired":true,"viewsText":null}"#)).unwrap();
        assert_eq!(expired.state.is_expired, Some(true));
        assert_eq!(expired.body, None);
        assert_eq!(expired.id, None);
        assert!(meta(&expired.state).is_empty());
        let captcha = parse(&page(
            r#"{"isCaptchaRequired":true,"captchaSettings":{"createTestUrl":"x"},"viewsText":2}"#,
        ))
        .unwrap();
        assert_eq!(captcha.state.is_captcha_required, Some(true));
        assert_eq!(meta(&captcha.state), ["Views: 2"]);
        let burn = parse(&page(r#"{"expireAfterRead":true,"viewsText":""}"#)).unwrap();
        assert_eq!(burn.state.expire_after_read, Some(true));
        assert!(meta(&burn.state).is_empty());
        assert_eq!(parse("<html>Article not found</html>"), None);
    }

    #[test]
    fn private_link_and_author() {
        let page = r#"<title>Prueba E - JustPaste.it</title><script>
      window.article = {"id":12345678};
      window.barOptions = {"displayOwnership":true,"premiumUserData":{"avatar":"\/static\/img\/avatar60.png","userName":"ExampleUser","userLink":"\/u\/ExampleUser"},"visibilityLevel":"private","isExpired":false,"linkSharingUrl":"https:\/\/justpaste.it\/ls\/abcde\/examplesecret123","linkSharingSecret":"examplesecret123"};
</script><div id="articleContent"><p>Paste privado de prueba.</p></div>"#;
        let article = parse(page).unwrap();
        assert_eq!(
            article.state.link_sharing_secret.as_deref(),
            Some("examplesecret123")
        );
        assert_eq!(
            author(&article.state),
            Some((
                "ExampleUser".to_string(),
                Some("https://justpaste.it/u/ExampleUser".to_string())
            ))
        );
        assert_eq!(
            article.body.as_deref(),
            Some("<p>Paste privado de prueba.</p>")
        );
        let hidden = State {
            display_ownership: Some(false),
            ..article.state
        };
        assert_eq!(author(&hidden), None);
    }

    #[test]
    fn api_content() {
        assert_eq!(
            clean_fragment(
                r#"<p style="x">Hola <a target="_blank" href="/other-page">otro</a></p>"#
            ),
            r#"<p>Hola <a href="/justpaste/other-page">otro</a></p>"#
        );
    }

    #[test]
    fn links() {
        assert_eq!(
            link("https://jpst.it/5mqw-").as_deref(),
            Some("/jpst/5mqw-")
        );
        assert_eq!(
            link("https://www.justpaste.it/abc?x=1").as_deref(),
            Some("/justpaste/abc")
        );
        assert_eq!(
            link("https://justpaste.it/redirect/abc/https%3A%2F%2Fjustpaste.it%2Fdef").as_deref(),
            Some("/justpaste/def")
        );
        assert_eq!(
            link("https://justpaste.it/redirect/abc/javascript%3Ax"),
            None
        );
        assert_eq!(
            link("https://example.org/x").as_deref(),
            Some("https://example.org/x")
        );
        assert_eq!(
            link("https://justpaste.it/ls/abcde/examplesecret123").as_deref(),
            Some("/justpaste/ls/abcde/examplesecret123")
        );
        assert_eq!(article_key("https://justpaste.it/a/b"), None);
        assert_eq!(article_key("https://justpaste.it/ls/a"), None);
        assert_eq!(article_key("https://notjustpaste.it/a"), None);
    }
}
