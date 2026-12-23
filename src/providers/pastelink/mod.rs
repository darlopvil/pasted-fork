//! pastelink.net: `pastelink.net/{id}` maps to `/pastelink/{id}`.
//!
//! Public pastes are shown right away. Password pastes are unlocked by the
//! visitor with an anonymous upstream session of their own, carried in an
//! encrypted cookie: pastelink remembers a right password in the session, and
//! the instance account is never used for them, so an unlocked paste stays
//! unlocked only for whoever knew the password. Captcha and login pastes are
//! fetched with the instance account, when one is set up.

mod account;
mod page;

use std::sync::Arc;

use axum::{
    Form, Router,
    body::Body,
    extract::{FromRef, Path, State},
    http::Response,
    response::{IntoResponse, Redirect},
    routing,
};
use axum_extra::extract::cookie::{Key, PrivateCookieJar};
use serde::{Deserialize, Serialize};
use sled::Db;

use crate::{
    client::{Client, ClientError},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        paste::{self, Paste},
        render::{create_html_response, safe_render_template},
        unsupported::{self, Unsupported},
        visitor,
    },
};
use account::Account;
use page::{Content, Page};

const SERVICE: &str = "pastelink.net";
const ORIGIN: &str = "https://pastelink.net";
const COOKIE: &str = "pastelink";
/// How long a visitor's unlocked password paste stays unlocked here.
const SESSION_SECS: i64 = 30 * 60;

#[derive(Clone)]
struct PastelinkState {
    client: Client,
    key: Key,
    account: Option<Arc<Account>>,
}

impl FromRef<PastelinkState> for Key {
    fn from_ref(state: &PastelinkState) -> Self {
        state.key.clone()
    }
}

pub fn router(db: &Db) -> Result<Router, Box<dyn std::error::Error>> {
    let client = Client::for_provider("pastelink")?;
    let account = Account::from_env(client.clone(), db)?.map(Arc::new);
    let state = PastelinkState {
        client,
        key: Key::generate(),
        account,
    };

    Ok(Router::new()
        .route("/pastelink/{id}", routing::get(view).post(unlock))
        .with_state(state))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    match path {
        [id] if host == "pastelink.net" && valid_id(id) => Some(local(id)),
        _ => None,
    }
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn upstream(id: &str) -> String {
    format!("{ORIGIN}/{id}")
}

fn local(id: &str) -> String {
    format!("/pastelink/{id}")
}

fn not_found() -> Response<Body> {
    error::render_error(Error::new(
        404,
        "Page not found".to_string(),
        ErrorSource::Internal,
    ))
}

fn gone(id: &str) -> Response<Body> {
    gone::render(&Gone {
        service: SERVICE,
        what: "paste",
        original_url: upstream(id),
    })
}

fn unexpected() -> Response<Body> {
    error::render_error(Error::new(
        502,
        "pastelink.net answered with a page this frontend doesn't understand".to_string(),
        ErrorSource::Upstream,
    ))
}

fn upstream_error(err: ClientError, id: &str) -> Response<Body> {
    if err.is_not_found() {
        gone(id)
    } else {
        error::construct_error(err)
    }
}

fn show(content: Content, id: &str) -> Response<Body> {
    let mut meta = Vec::new();
    if let Some(created) = content.created {
        meta.push(format!("Created {created}"));
    }
    meta.extend(content.views);
    paste::render(&Paste {
        service: SERVICE,
        title: content.title,
        meta,
        original_url: upstream(id),
        lines: content.lines,
        monospace: false,
    })
}

#[derive(Serialize)]
struct PasswordPage {
    service: &'static str,
    link: String,
    original_url: String,
    error: Option<String>,
}

fn password_form(id: &str, error: Option<String>) -> Response<Body> {
    let page = PasswordPage {
        service: SERVICE,
        link: local(id),
        original_url: upstream(id),
        error,
    };
    safe_render_template("pastelink/password.html", &page)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

async fn view(
    State(state): State<PastelinkState>,
    jar: PrivateCookieJar,
    Path(id): Path<String>,
) -> Response<Body> {
    if !valid_id(&id) {
        return not_found();
    }
    let cookies: Vec<(String, String)> =
        visitor::load(&jar, COOKIE, &local(&id)).unwrap_or_default();
    let session = state.client.session(cookies);
    let reply = match session.get(&upstream(&id)).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, &id),
    };
    // Missing pastes redirect away.
    if reply.is_redirect() {
        return gone(&id);
    }

    match page::parse(&reply.text()) {
        Page::Paste(content) => show(content, &id),
        Page::Password(_) => {
            let jar = visitor::store(jar, COOKIE, &local(&id), session.cookies(), SESSION_SECS);
            (jar, password_form(&id, None)).into_response()
        }
        Page::Captcha => with_account(&state, &id, false).await,
        Page::Login => with_account(&state, &id, true).await,
        Page::Other => unexpected(),
    }
}

/// Captcha and login pastes: pastelink shows them to logged-in accounts.
async fn with_account(state: &PastelinkState, id: &str, login: bool) -> Response<Body> {
    let Some(account) = &state.account else {
        let reason = if login {
            "It is only shown to logged-in pastelink accounts, and this instance has none set up."
        } else {
            "It is protected by a captcha that needs JavaScript, and this instance has no pastelink account set up to skip it."
        };
        return unsupported::render(&Unsupported {
            service: SERVICE,
            reason: reason.to_string(),
            original_url: upstream(id),
        });
    };

    let reply = match account.get(&upstream(id)).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, id),
    };
    if reply.is_redirect() {
        return gone(id);
    }
    match page::parse(&reply.text()) {
        Page::Paste(content) => show(content, id),
        Page::Captcha | Page::Login => {
            eprintln!("pastelink: the account is logged out; set a fresh PASTELINK_LOGIN");
            error::render_error(Error::new(
                503,
                "This instance's pastelink account is logged out, so this paste can't be shown. \
                 The instance admin needs to set a fresh PASTELINK_LOGIN."
                    .to_string(),
                ErrorSource::Internal,
            ))
        }
        Page::Password(_) | Page::Other => unexpected(),
    }
}

#[derive(Deserialize)]
struct Unlock {
    password: Option<String>,
}

async fn unlock(
    State(state): State<PastelinkState>,
    jar: PrivateCookieJar,
    Path(id): Path<String>,
    Form(form): Form<Unlock>,
) -> Response<Body> {
    if !valid_id(&id) {
        return not_found();
    }
    let cookies: Vec<(String, String)> =
        visitor::load(&jar, COOKIE, &local(&id)).unwrap_or_default();
    let session = state.client.session(cookies);
    // pastelink counts attempts in the session: start one first.
    if session.cookies().is_empty()
        && let Err(err) = session.get(&upstream(&id)).await
    {
        return upstream_error(err, &id);
    }

    let fields = vec![
        ("password".to_string(), form.password.unwrap_or_default()),
        ("submitbtn".to_string(), "Enter".to_string()),
    ];
    let reply = match session.post_form(&upstream(&id), fields).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, &id),
    };
    let jar = visitor::store(jar, COOKIE, &local(&id), session.cookies(), SESSION_SECS);

    if reply.is_redirect() {
        return (jar, Redirect::to(&local(&id))).into_response();
    }
    let response = match page::parse(&reply.text()) {
        // Right password: the session remembers it, so show the paste with a
        // GET, which reloads can repeat safely.
        Page::Paste(_) => Redirect::to(&local(&id)).into_response(),
        Page::Password(error) => password_form(
            &id,
            Some(error.unwrap_or_else(|| "Wrong password.".to_string())),
        ),
        Page::Captcha | Page::Login | Page::Other => unexpected(),
    };
    (jar, response).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert!(valid_id("313a72vk"));
        for id in ["", "a.b", "../x", "a/b", &"a".repeat(33)] {
            assert!(!valid_id(id), "{id}");
        }
        assert_eq!(upstream("abc"), "https://pastelink.net/abc");
        assert_eq!(local("abc"), "/pastelink/abc");
    }

    #[test]
    fn password_page_shows_pastelink_error() {
        let html = safe_render_template(
            "pastelink/password.html",
            &PasswordPage {
                service: SERVICE,
                link: local("abc"),
                original_url: upstream("abc"),
                error: Some("Incorrect password. This is attempt 1 of 5".to_string()),
            },
        )
        .expect("template renders");
        assert!(html.contains("action=\"/pastelink/abc\""));
        assert!(html.contains("Incorrect password. This is attempt 1 of 5"));
        assert!(html.contains("name=\"password\""));
    }
}
