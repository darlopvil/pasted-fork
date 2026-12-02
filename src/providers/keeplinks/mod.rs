//! keeplinks.org, a link protector: `keeplinks.org/p{n}/{id}` maps to
//! `/keeplinks/p{n}/{id}`.
//!
//! Its captcha is tied to the visitor's upstream session, so every visitor
//! gets their own: the cookies keeplinks sets for them travel in an encrypted
//! cookie of their own browser, scoped to that one link. The server keeps
//! nothing about visitors, and the visitor can neither read that cookie nor
//! forge the one keeplinks sets after a right answer.

mod page;

use axum::{
    Form, Router,
    body::Body,
    extract::{FromRef, Path, State},
    http::{Response, header},
    response::{IntoResponse, Redirect},
    routing,
};
use axum_extra::extract::cookie::{Cookie, Key, PrivateCookieJar, SameSite};
use serde::{Deserialize, Serialize};

use crate::{
    client::{Client, ClientError, Session},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        links::{self, Links},
        render::{create_html_response, safe_render_template},
        unsupported::{self, Unsupported},
    },
};
use page::{Captcha, FormState, Page};

const SERVICE: &str = "keeplinks.org";
const ORIGIN: &str = "https://www.keeplinks.org";
const COOKIE: &str = "keeplinks";
/// How long a visitor has to unlock a link before starting over.
const SESSION_SECS: i64 = 30 * 60;

#[derive(Clone)]
struct KeeplinksState {
    client: Client,
    key: Key,
}

impl FromRef<KeeplinksState> for Key {
    fn from_ref(state: &KeeplinksState) -> Self {
        state.key.clone()
    }
}

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    let state = KeeplinksState {
        client: Client::for_provider("keeplinks")?,
        // Generated at start-up and only kept in memory: nothing to configure
        // or leak. A restart just makes visitors start their captcha again.
        key: Key::generate(),
    };

    Ok(Router::new()
        .route("/keeplinks/{page}/{id}", routing::get(view).post(answer))
        .route(
            "/keeplinks/{page}/{id}/captcha",
            routing::get(captcha_image),
        )
        .route(
            "/keeplinks/{page}/{id}/captcha-audio",
            routing::get(captcha_audio),
        )
        .with_state(state))
}

/// A link, validated so it can only point at a keeplinks.org link page.
struct Link {
    page: String,
    id: String,
}

impl Link {
    fn new(page: String, id: String) -> Option<Self> {
        let page_ok = page
            .strip_prefix('p')
            .is_some_and(|n| (1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()));
        let id_ok = (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric());
        (page_ok && id_ok).then_some(Self { page, id })
    }

    fn upstream(&self) -> String {
        format!("{ORIGIN}/{}/{}", self.page, self.id)
    }

    fn local(&self) -> String {
        format!("/keeplinks/{}/{}", self.page, self.id)
    }
}

/// What a visitor's encrypted cookie holds for one link.
#[derive(Serialize, Deserialize)]
struct Stored {
    link: String,
    expires: i64,
    cookies: Vec<(String, String)>,
    form: FormState,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn load(jar: &PrivateCookieJar, link: &Link) -> Option<Stored> {
    let stored: Stored = serde_json::from_str(jar.get(COOKIE)?.value()).ok()?;
    (stored.link == link.local() && stored.expires > now()).then_some(stored)
}

fn store(
    jar: PrivateCookieJar,
    link: &Link,
    session: &Session,
    form: FormState,
) -> PrivateCookieJar {
    let stored = Stored {
        link: link.local(),
        expires: now() + SESSION_SECS,
        cookies: session.cookies(),
        form,
    };
    let Ok(value) = serde_json::to_string(&stored) else {
        return jar;
    };
    // No Max-Age: the browser drops it when closed, and `expires` above ends
    // it sooner on our side.
    jar.add(
        Cookie::build((COOKIE, value))
            .path(link.local())
            .http_only(true)
            .secure(true)
            .same_site(SameSite::Lax),
    )
}

fn upstream_error(err: ClientError, link: &Link) -> Response<Body> {
    if err.is_not_found() {
        gone(link)
    } else {
        error::construct_error(err)
    }
}

fn gone(link: &Link) -> Response<Body> {
    gone::render(&Gone {
        service: SERVICE,
        what: "link",
        original_url: link.upstream(),
    })
}

fn not_found() -> Response<Body> {
    error::render_error(Error::new(
        404,
        "Page not found".to_string(),
        ErrorSource::Internal,
    ))
}

fn unexpected() -> Response<Body> {
    error::render_error(Error::new(
        502,
        "keeplinks.org answered with a page this frontend doesn't understand".to_string(),
        ErrorSource::Upstream,
    ))
}

/// Step 2 of keeplinks' flow: "Click To Proceed".
async fn proceed(session: &Session, link: &Link) -> Result<Page, ClientError> {
    let reply = session
        .post_form(
            &link.upstream(),
            vec![("showpageval".to_string(), "1".to_string())],
        )
        .await?;
    Ok(page::parse(&reply.text()))
}

async fn view(
    State(state): State<KeeplinksState>,
    jar: PrivateCookieJar,
    Path((page, id)): Path<(String, String)>,
) -> Response<Body> {
    let Some(link) = Link::new(page, id) else {
        return not_found();
    };
    let cookies = load(&jar, &link)
        .map(|stored| stored.cookies)
        .unwrap_or_default();
    let session = state.client.session(cookies);

    // Step 1: the link page. Once unlocked, it already lists the links.
    let page = match session.get(&link.upstream()).await {
        Ok(reply) => page::parse(&reply.text()),
        Err(err) => return upstream_error(err, &link),
    };
    let page = match page {
        Page::Other => match proceed(&session, &link).await {
            Ok(page) => page,
            Err(err) => return upstream_error(err, &link),
        },
        page => page,
    };
    show(page, jar, &session, &link, None)
}

#[derive(Deserialize)]
struct Answer {
    answer: Option<String>,
    password: Option<String>,
}

async fn answer(
    State(state): State<KeeplinksState>,
    jar: PrivateCookieJar,
    Path((page, id)): Path<(String, String)>,
    Form(answer): Form<Answer>,
) -> Response<Body> {
    let Some(link) = Link::new(page, id) else {
        return not_found();
    };
    // Without a live session there is no captcha to answer: start over.
    let Some(stored) = load(&jar, &link) else {
        return Redirect::to(&link.local()).into_response();
    };
    let session = state.client.session(stored.cookies.clone());

    // Step 3: the protection form, with its hidden fields as served.
    let mut fields = vec![
        ("myhiddenpwd", String::new()),
        ("kl_ab", "0".to_string()),
        ("hiddenaction", "Q2hlY2tJbmZv".to_string()),
        ("captchatype", stored.form.captchatype.clone()),
        ("hiddencaptcha", stored.form.hiddencaptcha.clone()),
        ("hiddenpwd", stored.form.hiddenpwd.clone()),
    ];
    if let Some(captcha) = Captcha::of(&stored.form) {
        fields.push((captcha.field(), answer.answer.unwrap_or_default()));
    }
    if stored.form.has_password() {
        fields.push(("password", answer.password.unwrap_or_default()));
    }
    let fields = fields
        .into_iter()
        .map(|(name, value)| (name.to_string(), value))
        .collect();

    let reply = match session.post_form(&link.upstream(), fields).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, &link),
    };

    // Step 4: a right answer redirects back to the link, with the cookie that
    // unlocks it set by keeplinks itself.
    if reply.is_redirect() {
        let jar = store(jar, &link, &session, stored.form);
        return (jar, Redirect::to(&link.local())).into_response();
    }

    let html = reply.text();
    let error = if page::wrong_password(&html) {
        "Wrong password."
    } else {
        "That wasn't right. Try again with the new captcha."
    };
    let page = match page::parse(&html) {
        Page::Other => match proceed(&session, &link).await {
            Ok(page) => page,
            Err(err) => return upstream_error(err, &link),
        },
        page => page,
    };
    show(page, jar, &session, &link, Some(error))
}

#[derive(Serialize)]
struct ProtectedPage {
    service: &'static str,
    link: String,
    original_url: String,
    captcha: Option<Captcha>,
    audio: bool,
    password: bool,
    error: Option<&'static str>,
    /// Keeps browsers from showing a cached captcha.
    nonce: i64,
}

fn show(
    page: Page,
    jar: PrivateCookieJar,
    session: &Session,
    link: &Link,
    error: Option<&'static str>,
) -> Response<Body> {
    match page {
        Page::Links(urls) => links::render(&Links {
            service: SERVICE,
            original_url: link.upstream(),
            links: urls,
        }),
        Page::Gone => gone(link),
        Page::Unsupported(captcha) => unsupported::render(&Unsupported {
            service: SERVICE,
            reason: format!("It is protected by a {captcha} captcha, which needs JavaScript."),
            original_url: link.upstream(),
        }),
        Page::Protected(form) => {
            let captcha = Captcha::of(&form);
            let protected = ProtectedPage {
                service: SERVICE,
                link: link.local(),
                original_url: link.upstream(),
                captcha,
                audio: captcha == Some(Captcha::Basic),
                password: form.has_password(),
                error,
                nonce: chrono::Utc::now().timestamp_millis(),
            };
            let jar = store(jar, link, session, form);
            let response = safe_render_template("keeplinks/protected.html", &protected)
                .and_then(|html| create_html_response(html, 200))
                .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)));
            (jar, response).into_response()
        }
        Page::Other => unexpected(),
    }
}

async fn captcha_image(
    State(state): State<KeeplinksState>,
    jar: PrivateCookieJar,
    Path((page, id)): Path<(String, String)>,
) -> Response<Body> {
    let Some(link) = Link::new(page, id) else {
        return not_found();
    };
    let Some(stored) = load(&jar, &link) else {
        return not_found();
    };
    let Some(captcha) = Captcha::of(&stored.form) else {
        return not_found();
    };
    let url = match captcha {
        // Securimage only uses `sid` to dodge caches.
        Captcha::Basic => format!(
            "{ORIGIN}{}?sid={}",
            captcha.image_path(),
            chrono::Utc::now().timestamp_millis()
        ),
        _ => format!("{ORIGIN}{}", captcha.image_path()),
    };
    media(&state, jar, &link, stored, &url, "image/").await
}

async fn captcha_audio(
    State(state): State<KeeplinksState>,
    jar: PrivateCookieJar,
    Path((page, id)): Path<(String, String)>,
) -> Response<Body> {
    let Some(link) = Link::new(page, id) else {
        return not_found();
    };
    let Some(stored) = load(&jar, &link) else {
        return not_found();
    };
    if Captcha::of(&stored.form) != Some(Captcha::Basic) {
        return not_found();
    }
    let url = format!("{ORIGIN}/basiccaptcha/securimage_play.php");
    media(&state, jar, &link, stored, &url, "audio/").await
}

/// Relays a captcha image or audio fetched with the visitor's session. Only
/// the expected kind of content is relayed, so nothing else from keeplinks can
/// end up served from this site.
async fn media(
    state: &KeeplinksState,
    jar: PrivateCookieJar,
    link: &Link,
    stored: Stored,
    url: &str,
    kind: &str,
) -> Response<Body> {
    let session = state.client.session(stored.cookies.clone());
    let reply = match session.get(url).await {
        Ok(reply) => reply,
        Err(err) => return error::construct_error(err),
    };
    let Some(content_type) = reply.content_type.filter(|t| t.starts_with(kind)) else {
        return unexpected();
    };
    let jar = store(jar, link, &session, stored.form);
    (
        jar,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        reply.body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_accept_keeplinks_shapes() {
        assert!(Link::new("p15".into(), "10jscgo3rqihp".into()).is_some());
        assert!(Link::new("p63".into(), "AAAA".into()).is_some());
        for (page, id) in [
            ("15", "abc"),
            ("p", "abc"),
            ("p12345", "abc"),
            ("px", "abc"),
            ("p15", ""),
            ("p15", "../login"),
            ("p15", "a.b"),
            ("p15", &"a".repeat(33)),
        ] {
            assert!(Link::new(page.into(), id.into()).is_none(), "{page}/{id}");
        }
    }

    #[test]
    fn link_urls() {
        let link = Link::new("p15".into(), "abc".into()).unwrap();
        assert_eq!(link.upstream(), "https://www.keeplinks.org/p15/abc");
        assert_eq!(link.local(), "/keeplinks/p15/abc");
    }

    #[test]
    fn protected_page_renders_each_variant() {
        for (captcha, password) in [
            (Some(Captcha::Basic), false),
            (Some(Captcha::Cool), true),
            (None, true),
        ] {
            let html = safe_render_template(
                "keeplinks/protected.html",
                &ProtectedPage {
                    service: SERVICE,
                    link: "/keeplinks/p15/abc".to_string(),
                    original_url: "https://www.keeplinks.org/p15/abc".to_string(),
                    captcha,
                    audio: captcha == Some(Captcha::Basic),
                    password,
                    error: Some("Wrong password."),
                    nonce: 1,
                },
            )
            .expect("template renders");
            assert!(html.contains("action=\"/keeplinks/p15/abc\""));
            assert!(html.contains("Wrong password."));
            assert_eq!(html.contains("/captcha?t=1"), captcha.is_some());
            assert_eq!(
                html.contains("captcha-audio"),
                captcha == Some(Captcha::Basic)
            );
            assert_eq!(html.contains("name=\"password\""), password);
        }
    }
}
