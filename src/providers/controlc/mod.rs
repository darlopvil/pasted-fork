//! controlc.com: `controlc.com/{id}` maps to `/controlc/{id}`.
//!
//! Public pastes come whole in the page, for guests too. Password pastes ask
//! for a Turnstile captcha along with the password, even when logged in, so
//! they can't be shown here. controlc used to hide public pastes from guests
//! too, until a script passed a Turnstile captcha: if a page comes without
//! its content again, it is fetched with the optional `CONTROLC_SESSION`
//! account cookie, which controlc doesn't rotate and keeps for 30 days.

mod page;

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::Response,
    routing,
};

use crate::{
    client::{Client, ClientError},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        paste::{self, Paste},
        unsupported::{self, Unsupported},
    },
};
use page::{Content, Page};

const SERVICE: &str = "controlc.com";
const ORIGIN: &str = "https://controlc.com";
const SESSION_COOKIE: &str = "__Host-controlc_session";

#[derive(Clone)]
struct ControlcState {
    client: Client,
    session: Option<String>,
}

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    let session = std::env::var("CONTROLC_SESSION")
        .map(|value| value.trim().to_string())
        .ok()
        .filter(|value| !value.is_empty());
    match session {
        Some(_) => println!("controlc: account session set up"),
        None => println!("controlc: no account session set up (CONTROLC_SESSION)"),
    }
    let state = ControlcState {
        client: Client::for_provider("controlc")?,
        session,
    };

    Ok(Router::new()
        .route("/controlc/{id}", routing::get(view))
        .with_state(state))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    match path {
        [id] if host == "controlc.com" && valid_id(id) => Some(format!("/controlc/{id}")),
        _ => None,
    }
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn upstream(id: &str) -> String {
    format!("{ORIGIN}/{id}")
}

fn not_found() -> Response<Body> {
    error::render_error(Error::new(
        404,
        "Page not found".to_string(),
        ErrorSource::Internal,
    ))
}

fn upstream_error(err: ClientError, id: &str) -> Response<Body> {
    if err.is_not_found() {
        // Missing and self-destructed pastes answer 404.
        gone::render(&Gone {
            service: SERVICE,
            what: "paste",
            original_url: upstream(id),
        })
    } else {
        error::construct_error(err)
    }
}

fn unexpected() -> Response<Body> {
    error::render_error(Error::new(
        502,
        "controlc.com answered with a page this frontend doesn't understand".to_string(),
        ErrorSource::Upstream,
    ))
}

fn date(timestamp: i64) -> Option<String> {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|date| date.format("%Y-%m-%d %H:%M UTC").to_string())
}

fn show(content: Content, id: &str) -> Response<Body> {
    let mut meta = Vec::new();
    if let Some(created) = content.created.and_then(date) {
        meta.push(format!("Created {created}"));
    }
    if let Some(expires) = content.expires.and_then(date) {
        meta.push(format!("Self-destructs {expires}"));
    }
    if let Some(views) = content.views {
        meta.push(format!("Views: {views}"));
    }
    if let Some(chars) = content.chars {
        meta.push(format!("{chars} chars"));
    }
    paste::render(&Paste {
        service: SERVICE,
        title: content.title,
        meta,
        original_url: upstream(id),
        lines: content.lines,
        monospace: true,
    })
}

fn password_protected(id: &str) -> Response<Body> {
    unsupported::render(&Unsupported {
        service: SERVICE,
        reason: "It is password protected, and controlc.com asks for a captcha that needs \
                 JavaScript along with the password."
            .to_string(),
        original_url: upstream(id),
    })
}

async fn view(State(state): State<ControlcState>, Path(id): Path<String>) -> Response<Body> {
    if !valid_id(&id) {
        return not_found();
    }
    // A fresh session per request, so nothing controlc sets is shared
    // between visitors.
    let reply = match state.client.session(Vec::new()).get(&upstream(&id)).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, &id),
    };
    if reply.is_redirect() {
        return unexpected();
    }
    match page::parse(&reply.text()) {
        Page::Paste(content) => show(content, &id),
        Page::Password => password_protected(&id),
        Page::Hidden => with_session(&state, &id).await,
    }
}

/// A paste controlc hides from guests: only an account session gets it.
async fn with_session(state: &ControlcState, id: &str) -> Response<Body> {
    let Some(session) = &state.session else {
        return unsupported::render(&Unsupported {
            service: SERVICE,
            reason: "controlc.com only shows it after a captcha that needs JavaScript, and this \
                     instance has no controlc account session set up to skip it."
                .to_string(),
            original_url: upstream(id),
        });
    };
    let cookies = vec![(SESSION_COOKIE.to_string(), session.clone())];
    let reply = match state.client.session(cookies).get(&upstream(id)).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, id),
    };
    match page::parse(&reply.text()) {
        Page::Paste(content) => show(content, id),
        Page::Password => password_protected(id),
        Page::Hidden => {
            eprintln!("controlc: the account session expired; set a fresh CONTROLC_SESSION");
            error::render_error(Error::new(
                503,
                "This instance's controlc account session has expired, so this paste can't be \
                 shown. The instance admin needs to set a fresh CONTROLC_SESSION."
                    .to_string(),
                ErrorSource::Internal,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert!(valid_id("zjb691i6"));
        for id in ["", "a.b", "../x", &"a".repeat(33)] {
            assert!(!valid_id(id), "{id}");
        }
        assert_eq!(upstream("abc"), "https://controlc.com/abc");
    }

    #[test]
    fn dates_are_utc() {
        assert_eq!(date(1796484093).as_deref(), Some("2026-12-05 15:21 UTC"));
    }
}
