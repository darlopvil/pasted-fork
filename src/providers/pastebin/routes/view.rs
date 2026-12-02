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
    },
};
use axum::{
    Form, Json, Router,
    body::Body,
    extract::{Path, State},
    response::{IntoResponse, Response},
    routing,
};
use serde::{Deserialize, Serialize};

// Helper function to safely parse paste from HTML
fn parse_paste_safe(dom: &scraper::Html) -> Result<Paste, Response<Body>> {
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
            .header("Content-Type", "text/plain")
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
            .header("Content-Type", "text/plain")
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

async fn view_clone(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let dom = state.client.get_html(format!("{URL}/{id}").as_str()).await;

    match dom {
        Ok(dom) => {
            let paste = match parse_paste_safe(&dom) {
                Ok(p) => p,
                Err(e) => return e,
            };
            match safe_render_template("pastebin/post.html", &paste) {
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
                    let js_content =
                        format!("document.write('{}');", rendered.replace('\'', "\\'"));
                    match Response::builder()
                        .status(200)
                        .header("Content-Type", "text/javascript")
                        .body(Body::from(js_content))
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
                    Ok(response) => response,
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
    let csrf = match state.client.get_html(format!("{URL}/{id}").as_str()).await {
        Ok(dom) => paste::get_csrftoken(&dom).unwrap_or_default(),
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

    let dom = state
        .client
        .post_html(format!("{URL}/{id}").as_str(), form)
        .await;

    match dom {
        Ok(dom) => {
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

async fn view(State(state): State<AppState>, Path(id): Path<String>) -> impl IntoResponse {
    let dom = match state.client.get_html(format!("{URL}/{id}").as_str()).await {
        Ok(dom) => dom,
        Err(err) => return upstream_error(err, &id),
    };

    let rendered = if paste::is_locked(&dom) {
        let lock_screen = LockScreen {
            id,
            burn: paste::is_burn(&dom),
        };
        match safe_render_template("pastebin/locked.html", &lock_screen) {
            Ok(content) => content,
            Err(app_err) => return error::render_error(PasteError::from(app_err)),
        }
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
