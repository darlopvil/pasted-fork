use crate::{
    client::ClientError,
    providers::pastebin::{
        constants::URL,
        parsers::{
            FromHtml as _,
            paste::{self, Paste},
        },
    },
    state::AppState,
    web::{
        error::{self, Error as PasteError, ErrorSource},
        gone::{self, Gone},
        render::{create_html_response, safe_render_template},
        security,
    },
};
use axum::{
    Form, Json, Router,
    body::Body,
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Redirect, Response},
    routing,
};
use scraper::Html;
use serde::{Deserialize, Serialize};

// Helper function to safely parse paste from HTML
fn parse_paste_safe(dom: &Html) -> Result<Paste, Response<Body>> {
    Paste::from_html(dom).map_err(|e| {
        error::render_error(PasteError::new(
            500,
            format!("Failed to parse paste: {}", e),
            ErrorSource::Internal,
        ))
    })
}

// Pastebin answers 404 for pastes that were deleted, removed or expired.
fn upstream_error(err: ClientError, id: &str) -> Response<Body> {
    if err.is_not_found() {
        gone::render(&Gone {
            service: "Pastebin",
            what: "paste",
            original_url: format!("{URL}/{id}"),
        })
    } else {
        error::construct_error(err)
    }
}

#[derive(Serialize)]
struct Page {
    id: String,
}

#[derive(Serialize)]
struct LockScreen {
    id: String,
    burn: bool,
    error: Option<&'static str>,
}

#[derive(Deserialize)]
struct Unlock {
    password: Option<String>,
}

pub fn get_router(state: AppState) -> Router {
    Router::new()
        .route("/raw/{id}", routing::get(view_raw))
        .route("/json/{id}", routing::get(view_json))
        .route("/dl/{id}", routing::get(view_download))
        .route("/print/{id}", routing::get(view_print))
        .route("/clone/{id}", routing::get(view_clone))
        .route("/embed/{id}", routing::get(view_embed))
        .route("/embed_js/{id}", routing::get(view_embed_js))
        .route("/embed_iframe/{id}", routing::get(view_embed_iframe))
        .route("/{id}", routing::get(view).post(view_locked))
        .with_state(state)
}

async fn view_raw(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let content = state
        .client
        .get_string(format!("{URL}/raw/{id}").as_str())
        .await;

    match content {
        Ok(content) => match Response::builder()
            .status(200)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(Body::from(content))
        {
            Ok(response) => response,
            Err(e) => error::render_error(PasteError::new(
                500,
                format!("Failed to build response: {}", e),
                ErrorSource::Internal,
            )),
        },
        Err(err) => upstream_error(err, &id),
    }
}

async fn view_json(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    match state.client.get_html(format!("{URL}/{id}").as_str()).await {
        Ok(dom) => {
            let paste = match parse_paste_safe(&dom) {
                Ok(p) => p,
                Err(e) => return e,
            };
            Json(paste).into_response()
        }
        Err(err) => upstream_error(err, &id),
    }
}

async fn view_download(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let content = state
        .client
        .get_string(format!("{URL}/raw/{id}").as_str())
        .await;

    match content {
        Ok(content) => match Response::builder()
            .status(200)
            .header("Content-Type", "text/plain; charset=utf-8")
            .header(
                "Content-Disposition",
                format!("attachment; filename=\"{id}.txt\""),
            )
            .body(Body::from(content))
        {
            Ok(response) => response,
            Err(e) => error::render_error(PasteError::new(
                500,
                format!("Failed to build download response: {}", e),
                ErrorSource::Internal,
            )),
        },
        Err(err) => upstream_error(err, &id),
    }
}

async fn view_print(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let dom = state.client.get_html(format!("{URL}/{id}").as_str()).await;

    match dom {
        Ok(dom) => {
            let paste = match parse_paste_safe(&dom) {
                Ok(p) => p,
                Err(e) => return e,
            };
            match safe_render_template("pastebin/print.html", &paste) {
                Ok(rendered) => match create_html_response(rendered, 200) {
                    Ok(response) => response,
                    Err(app_err) => error::render_error(PasteError::from(app_err)),
                },
                Err(app_err) => error::render_error(PasteError::from(app_err)),
            }
        }
        Err(err) => upstream_error(err, &id),
    }
}

/// Pastebin's address to write a copy of a paste: the text to copy is here.
async fn view_clone(Path(id): Path<String>) -> Redirect {
    Redirect::to(&format!("/{id}"))
}

async fn view_embed(Path(id): Path<String>) -> impl IntoResponse {
    let page = Page { id };
    match safe_render_template("pastebin/embed.html", &page) {
        Ok(rendered) => match create_html_response(rendered, 200) {
            Ok(response) => response,
            Err(app_err) => error::render_error(PasteError::from(app_err)),
        },
        Err(app_err) => error::render_error(PasteError::from(app_err)),
    }
}

/// A script that writes `html` where it is included. The string is written as
/// JSON, so nothing in a paste (quotes, backslashes, `\x3c`...) can end it or
/// turn into markup on the page of whoever embeds it.
fn document_write(html: &str) -> String {
    format!("document.write({});", serde_json::Value::from(html))
}

async fn view_embed_js(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let dom = state.client.get_html(format!("{URL}/{id}").as_str()).await;

    match dom {
        Ok(dom) => {
            let paste = match parse_paste_safe(&dom) {
                Ok(p) => p,
                Err(e) => return e,
            };
            match safe_render_template("pastebin/embed_iframe.html", &paste) {
                Ok(rendered) => {
                    match Response::builder()
                        .status(200)
                        .header("Content-Type", "text/javascript; charset=utf-8")
                        .body(Body::from(document_write(&rendered)))
                    {
                        Ok(response) => response,
                        Err(e) => error::render_error(PasteError::new(
                            500,
                            format!("Failed to build JS response: {}", e),
                            ErrorSource::Internal,
                        )),
                    }
                }
                Err(app_err) => error::render_error(PasteError::from(app_err)),
            }
        }
        Err(err) => upstream_error(err, &id),
    }
}

async fn view_embed_iframe(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let dom = state.client.get_html(format!("{URL}/{id}").as_str()).await;

    match dom {
        Ok(dom) => {
            let paste = match parse_paste_safe(&dom) {
                Ok(p) => p,
                Err(e) => return e,
            };
            match safe_render_template("pastebin/embed_iframe.html", &paste) {
                Ok(rendered) => match create_html_response(rendered, 200) {
                    Ok(mut response) => {
                        response
                            .headers_mut()
                            .insert(header::CONTENT_SECURITY_POLICY, security::EMBEDDED);
                        response
                    }
                    Err(app_err) => error::render_error(PasteError::from(app_err)),
                },
                Err(app_err) => error::render_error(PasteError::from(app_err)),
            }
        }
        Err(err) => upstream_error(err, &id),
    }
}

async fn view_locked(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Form(data): Form<Unlock>,
) -> impl IntoResponse {
    // A session of their own, so what one visitor unlocks stays theirs.
    let session = state.client.session(Vec::new());
    let url = format!("{URL}/{id}");
    let csrf = match session.get(&url).await {
        Ok(reply) => paste::get_csrftoken(&Html::parse_document(&reply.text())).unwrap_or_default(),
        Err(err) => return upstream_error(err, &id),
    };

    let form = vec![
        ("_csrf-frontend".to_string(), csrf),
        (
            "PostPasswordVerificationForm[password]".to_string(),
            data.password.unwrap_or_default(),
        ),
        ("is_burn".to_string(), "1".to_string()),
    ];

    match session.post_form(&url, form).await {
        Ok(reply) => {
            let dom = Html::parse_document(&reply.text());
            if paste::is_locked(&dom) {
                return lock_screen(id, &dom, Some("Wrong password."));
            }
            let paste = match parse_paste_safe(&dom) {
                Ok(p) => p,
                Err(e) => return e,
            };
            match safe_render_template("pastebin/view.html", &paste) {
                Ok(rendered) => match create_html_response(rendered, 200) {
                    Ok(response) => response,
                    Err(app_err) => error::render_error(PasteError::from(app_err)),
                },
                Err(app_err) => error::render_error(PasteError::from(app_err)),
            }
        }
        Err(err) => upstream_error(err, &id),
    }
}

fn lock_screen(id: String, dom: &Html, error: Option<&'static str>) -> Response<Body> {
    let page = LockScreen {
        id,
        burn: paste::is_burn(dom),
        error,
    };
    safe_render_template("pastebin/locked.html", &page)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(PasteError::from(app_err)))
}

async fn view(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let dom = match state.client.get_html(format!("{URL}/{id}").as_str()).await {
        Ok(dom) => dom,
        Err(err) => return upstream_error(err, &id),
    };

    let rendered = if paste::is_locked(&dom) {
        return lock_screen(id, &dom, None);
    } else if paste::is_burn(&dom) {
        let page = Page { id };
        match safe_render_template("pastebin/burn.html", &page) {
            Ok(content) => content,
            Err(app_err) => return error::render_error(PasteError::from(app_err)),
        }
    } else {
        let paste = match parse_paste_safe(&dom) {
            Ok(p) => p,
            Err(e) => return e,
        };
        match safe_render_template("pastebin/view.html", &paste) {
            Ok(content) => content,
            Err(app_err) => return error::render_error(PasteError::from(app_err)),
        }
    };

    match create_html_response(rendered, 200) {
        Ok(response) => response,
        Err(app_err) => error::render_error(PasteError::from(app_err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_script_is_one_string() {
        let html = "<p>it's \\x3cscript\\x3e \"</p>\n";
        let script = document_write(html);
        let json = script
            .strip_prefix("document.write(")
            .and_then(|rest| rest.strip_suffix(");"))
            .expect("one call");
        assert_eq!(serde_json::from_str::<String>(json).expect("json"), html);
        assert!(!script.contains('\n'));
        assert!(script.contains("\\\\x3cscript"));
    }

    #[test]
    fn wrong_password_shows_the_form_again() {
        let html = safe_render_template(
            "pastebin/locked.html",
            &LockScreen {
                id: "abc".to_string(),
                burn: false,
                error: Some("Wrong password."),
            },
        )
        .expect("template renders");
        assert!(html.contains("Wrong password."));
        assert!(html.contains("name=\"password\""));
    }

    #[test]
    fn removed_paste_gets_the_gone_page() {
        let err = ClientError::UreqError(ureq::Error::StatusCode(404));
        assert_eq!(upstream_error(err, "abc").status(), 404);
    }

    #[test]
    fn upstream_failures_keep_the_error_page() {
        let err = ClientError::UreqError(ureq::Error::StatusCode(503));
        assert_eq!(upstream_error(err, "abc").status(), 503);
        let err = ClientError::UreqError(ureq::Error::Timeout(ureq::Timeout::Global));
        assert_eq!(upstream_error(err, "abc").status(), 502);
    }
}
