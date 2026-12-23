//! pastes.io: `pastes.io/{slug}` maps to `/pastesio/{slug}`.
//!
//! Pastes come from pastes.io's documented public API, which needs no key
//! but allows each address a hundred reads a day. The text is shown as is,
//! with its web addresses as links; image and video attachments go through
//! the media proxy, other files are links. Pastes with a password ask for
//! it here and send it to the API.

mod page;

use axum::{
    Form, Router,
    body::Body,
    extract::{Path, State},
    http::Response,
    routing,
};
use serde::{Deserialize, Serialize};

use crate::{
    client::{Client, ClientError, Reply},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        render::{create_html_response, safe_render_template},
        rich::{self, RichPage},
    },
};

const SERVICE: &str = "pastes.io";
const ORIGIN: &str = "https://pastes.io";

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .route("/pastesio/{slug}", routing::get(view).post(unlock))
        .with_state(Client::for_provider("pastesio")?))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    match path {
        [slug] if host == "pastes.io" && valid_slug(slug) => Some(local(slug)),
        _ => None,
    }
}

fn valid_slug(slug: &str) -> bool {
    (1..=100).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn upstream(slug: &str) -> String {
    format!("{ORIGIN}/{slug}")
}

fn api(slug: &str) -> String {
    format!("{ORIGIN}/api/pastes/{slug}")
}

fn local(slug: &str) -> String {
    format!("/pastesio/{slug}")
}

fn not_found() -> Response<Body> {
    error::render_error(Error::new(
        404,
        "Page not found".to_string(),
        ErrorSource::Internal,
    ))
}

fn status(err: &ClientError) -> Option<u16> {
    match err {
        ClientError::UreqError(ureq::Error::StatusCode(code)) => Some(*code),
        _ => None,
    }
}

#[derive(Serialize)]
struct PasswordPage {
    service: &'static str,
    link: String,
    original_url: String,
    error: Option<String>,
}

fn password_form(slug: &str, error: Option<String>) -> Response<Body> {
    let page = PasswordPage {
        service: SERVICE,
        link: local(slug),
        original_url: upstream(slug),
        error,
    };
    safe_render_template("pastesio/password.html", &page)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

/// Shows what the API answered, `wrong_password` being the error for a
/// password that didn't open the paste.
fn answer(
    result: Result<Reply, ClientError>,
    slug: &str,
    wrong_password: Option<&str>,
) -> Response<Body> {
    let reply = match result {
        Ok(reply) => reply,
        Err(err) => {
            return match status(&err) {
                Some(404) => gone::render(&Gone {
                    service: SERVICE,
                    what: "paste",
                    original_url: upstream(slug),
                }),
                Some(401) => password_form(slug, wrong_password.map(str::to_string)),
                Some(429) => error::render_error(Error::new(
                    429,
                    "This instance has used up today's pastes.io reads (they reset at 00:00 \
                     UTC). Try later, or open the original."
                        .to_string(),
                    ErrorSource::Upstream,
                )),
                _ => error::construct_error(err),
            };
        }
    };
    let Some(paste) = page::parse(&reply.body) else {
        return error::render_error(Error::new(
            502,
            "pastes.io answered with something this frontend doesn't understand".to_string(),
            ErrorSource::Upstream,
        ));
    };
    rich::render(&RichPage {
        service: SERVICE,
        title: paste.title,
        show_title: true,
        author: None,
        meta: paste.meta,
        warning: None,
        body: paste.body,
        original_url: upstream(slug),
    })
}

async fn view(State(client): State<Client>, Path(slug): Path<String>) -> Response<Body> {
    if !valid_slug(&slug) {
        return not_found();
    }
    let result = client.session(Vec::new()).get_json(&api(&slug)).await;
    answer(result, &slug, None)
}

#[derive(Deserialize)]
struct PasswordForm {
    password: Option<String>,
}

async fn unlock(
    State(client): State<Client>,
    Path(slug): Path<String>,
    Form(form): Form<PasswordForm>,
) -> Response<Body> {
    if !valid_slug(&slug) {
        return not_found();
    }
    let password = form.password.unwrap_or_default();
    if password.is_empty() || password.len() > 1024 {
        return password_form(&slug, Some("Type the password.".to_string()));
    }
    let body = serde_json::json!({ "password": password }).to_string();
    let result = client
        .session(Vec::new())
        .post_json(&api(&slug), body)
        .await;
    answer(result, &slug, Some("Wrong password."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        for slug in ["bAwtxx3t", "P8j2x41F", "hello-from-the-api-123"] {
            assert!(valid_slug(slug), "{slug}");
        }
        for slug in ["", "a.b", "../x", "a/b", "a b", &"a".repeat(101)] {
            assert!(!valid_slug(slug), "{slug}");
        }
    }

    #[test]
    fn password_page_escapes_and_posts_back() {
        let html = safe_render_template(
            "pastesio/password.html",
            &PasswordPage {
                service: SERVICE,
                link: local("abc"),
                original_url: upstream("abc"),
                error: Some("<Wrong>".to_string()),
            },
        )
        .expect("template renders");
        assert!(html.contains(r#"<form method="post" action="/pastesio/abc">"#));
        assert!(html.contains("&lt;Wrong&gt;"));
        assert!(html.contains(r#"name="password""#));
        assert!(html.contains(r#"href="https://pastes.io/abc""#));
    }
}
