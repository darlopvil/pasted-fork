//! `/about`: what this fork is, what it changes from the original, and the
//! version this instance runs. `/info` is its old address.

use axum::{
    Json, Router,
    body::Body,
    response::{Redirect, Response},
    routing,
};
use serde::Serialize;
use std::sync::OnceLock;
use tera::Context;

use super::error::{Error, create_fallback_response, render_error};
use crate::templates::TEMPLATES;

pub static START_DATE: OnceLock<String> = OnceLock::new();

#[derive(Serialize)]
struct About {
    name: &'static str,
    version: &'static str,
    build_date: &'static str,
    start_date: &'static str,
}

fn get_about() -> About {
    About {
        name: "pasted-fork",
        version: env!("CARGO_PKG_VERSION"),
        build_date: env!("BUILD_DATE"),
        start_date: START_DATE.get().map(String::as_str).unwrap_or("Unknown"),
    }
}

pub fn router() -> Router {
    Router::new()
        .route("/about", routing::get(about))
        .route("/about/json", routing::get(async || Json(get_about())))
        .route(
            "/info",
            routing::get(async || Redirect::permanent("/about")),
        )
        .route(
            "/info/json",
            routing::get(async || Redirect::permanent("/about/json")),
        )
}

async fn about() -> Result<Response<Body>, Response<Body>> {
    let context =
        Context::from_serialize(&get_about()).map_err(|e| render_error(Error::from(e)))?;

    TEMPLATES
        .render("about.html", &context)
        .map(|html| {
            Response::builder()
                .status(200)
                .header("Content-Type", "text/html")
                .body(Body::new(html))
                .unwrap_or_else(|e| {
                    eprintln!("Failed to build about response: {}", e);
                    create_fallback_response("Internal server error")
                })
        })
        .map_err(|e| render_error(Error::from(e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn links_to_both_repositories() {
        let response = about().await.expect("about page");
        assert_eq!(response.status(), 200);
        let body = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("body");
        let html = String::from_utf8_lossy(&body);
        // Once in the page and once in the footer.
        for repo in [
            "https://github.com/darlopvil/pasted-fork\"",
            "https://github.com/Dragynfruit/pasted\"",
        ] {
            assert!(html.matches(repo).count() >= 2, "{repo}");
        }
        assert!(html.contains(env!("CARGO_PKG_VERSION")));
    }
}
