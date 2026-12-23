//! Pastebin's user icons, shown through this site so the visitor's browser
//! never talks to pastebin.com.
//!
//! As with the other media of this frontend, nothing is cached on the
//! server: each icon is fetched when asked for, and browsers may keep it
//! for 7 days.

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::StatusCode,
    response::Response,
    routing,
};

use crate::{
    providers::pastebin::constants::URL,
    state::AppState,
    web::{
        error::{Error, ErrorSource, construct_error, render_error},
        security,
    },
};

/// Where earlier versions kept every icon they fetched, without a limit.
const OLD_CACHE: &str = "icons";

pub fn get_router(state: AppState) -> Router {
    if let Err(err) = state.db.drop_tree(OLD_CACHE) {
        eprintln!("pastebin: couldn't remove the old icon cache: {err}");
    }
    Router::new()
        .route("/guest.png", routing::get(guest))
        .route("/{id0}/{id1}/{id2}/{id3}", routing::get(icon))
        .with_state(state)
}

async fn guest() -> Result<Response<Body>, Response<Body>> {
    Response::builder()
        .status(200)
        .header("Content-Type", "image/png")
        .header("Cache-Control", "public, max-age=31536000, immutable")
        .body(Body::from(include_bytes!("assets/guest.png").to_vec()))
        .map_err(|_e| {
            render_error(Error::new(
                StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                "Failed to serve guest image".to_string(),
                ErrorSource::Internal,
            ))
        })
}

fn bad_path() -> Response<Body> {
    render_error(Error::new(
        StatusCode::BAD_REQUEST.as_u16(),
        "Invalid image path".to_string(),
        ErrorSource::Internal,
    ))
}

/// The icon's path on pastebin.com, from `/imgs/{a}/{b}/{c}/{d}.jpg`: only
/// numbers, as pastebin names them.
fn icon_path(parts: [&str; 4]) -> Option<String> {
    let [a, b, c, file] = parts;
    let d = file.strip_suffix(".jpg")?;
    let numeric =
        |part: &str| (1..=20).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    [a, b, c, d]
        .into_iter()
        .all(numeric)
        .then(|| format!("{a}/{b}/{c}/{d}"))
}

async fn icon(
    State(state): State<AppState>,
    Path((id0, id1, id2, id3)): Path<(String, String, String, String)>,
) -> Result<Response<Body>, Response<Body>> {
    let path = icon_path([&id0, &id1, &id2, &id3]).ok_or_else(bad_path)?;
    let reply = state
        .client
        .session(Vec::new())
        .get(&format!("{URL}/cache/img/{path}.jpg"))
        .await
        .map_err(construct_error)?;
    let content_type = reply
        .content_type
        .filter(|content_type| security::is_media(content_type, "image/"))
        .ok_or_else(|| {
            render_error(Error::new(
                StatusCode::BAD_GATEWAY.as_u16(),
                "Pastebin didn't answer with an image".to_string(),
                ErrorSource::Upstream,
            ))
        })?;

    Response::builder()
        .status(200)
        .header("Content-Type", content_type)
        .header("Cache-Control", "public, max-age=604800")
        .header("Content-Security-Policy", security::MEDIA)
        .body(Body::from(reply.body))
        .map_err(|_e| {
            render_error(Error::new(
                StatusCode::INTERNAL_SERVER_ERROR.as_u16(),
                "Failed to serve icon image".to_string(),
                ErrorSource::Internal,
            ))
        })
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse as _;

    use super::*;

    #[tokio::test]
    async fn test_guest() {
        match guest().await {
            Ok(response) => assert_eq!(response.into_response().status(), 200),
            Err(err_resp) => {
                // Should not fail for the guest image since it's embedded
                panic!(
                    "Guest image should not fail: {:?}",
                    err_resp.into_response().status()
                );
            }
        }
    }

    #[test]
    fn icon_paths() {
        assert_eq!(
            icon_path(["22", "20", "25", "10674139.jpg"]).as_deref(),
            Some("22/20/25/10674139")
        );
        for parts in [
            ["22", "20", "25", "10674139.png"],
            ["22", "20", "25", "10674139"],
            ["..", "20", "25", "1.jpg"],
            ["22", "2a", "25", "1.jpg"],
            ["22", "", "25", "1.jpg"],
            ["22", "20", "25", ".jpg"],
        ] {
            assert_eq!(icon_path(parts), None, "{parts:?}");
        }
    }

    #[tokio::test]
    async fn old_cache_is_removed() {
        let db = sled::Config::new().temporary(true).open().expect("db");
        db.open_tree(OLD_CACHE)
            .expect("tree")
            .insert("22/20/25/1", b"jpeg".to_vec())
            .expect("insert");
        let state = AppState::new(
            crate::client::Client::for_provider("pastebin").expect("client"),
            db.clone(),
        );
        let _router = get_router(state);
        assert!(
            !db.tree_names()
                .iter()
                .any(|name| name == OLD_CACHE.as_bytes())
        );
    }

    #[tokio::test]
    async fn bad_paths_are_refused_without_asking_pastebin() {
        let state = AppState::new(
            crate::client::Client::for_provider("pastebin").expect("client"),
            sled::Config::new().temporary(true).open().expect("db"),
        );
        let response = icon(
            State(state),
            Path((
                "..".to_string(),
                "20".to_string(),
                "25".to_string(),
                "1.jpg".to_string(),
            )),
        )
        .await;
        let status = match response {
            Ok(resp) => resp.into_response().status(),
            Err(resp) => resp.into_response().status(),
        };
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}
