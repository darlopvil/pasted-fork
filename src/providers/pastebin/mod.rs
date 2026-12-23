//! Pastebin (pastebin.com). Its routes stay at the root of the site (`/{id}`,
//! `/archive`, `/u/{user}`, ...) so existing links and redirects keep working.

use axum::{
    Router,
    body::Body,
    extract::{RawPathParams, Request},
    http::Response,
    middleware::{self, Next},
    response::IntoResponse,
};
use sled::Db;

use crate::{client::Client, state::AppState, web::error};

pub mod constants;
pub mod parsers;
mod routes;

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    let state = AppState::new(Client::for_provider("pastebin")?, db);

    Ok(Router::new()
        .nest("/archive", routes::archive::get_router(state.clone()))
        .nest("/u", routes::users::get_router(state.clone()))
        .nest("/imgs", routes::imgs::get_router(state.clone()))
        .merge(routes::view::get_router(state))
        .route_layer(middleware::from_fn(check_params)))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    if host != "pastebin.com" {
        return None;
    }
    match path {
        ["archive"] => Some("/archive".to_string()),
        ["archive", format] if valid_param("format", format) => Some(format!("/archive/{format}")),
        ["u", user] if valid_param("username", user) => Some(format!("/u/{user}")),
        ["clone", id] | [id] if valid_param("id", id) => Some(format!("/{id}")),
        [view @ ("raw" | "dl" | "print" | "embed"), id] if valid_param("id", id) => {
            Some(format!("/{view}/{id}"))
        }
        _ => None,
    }
}

/// These routes take any address of one segment, so everything bots try
/// (`/.env`, `/wp-login.php`...) would become a request to pastebin.com.
/// Only what pastebin could have is asked for, and nothing that climbs up
/// the path (`..`).
async fn check_params(params: RawPathParams, request: Request, next: Next) -> Response<Body> {
    if params.iter().all(|(name, value)| valid_param(name, value)) {
        next.run(request).await
    } else {
        error::error_404().await.into_response()
    }
}

fn valid_param(name: &str, value: &str) -> bool {
    let shape = |max: usize, extra: &str| {
        (1..=max).contains(&value.len())
            && value.chars().any(|c| c != '.')
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    match name {
        "id" => shape(16, ""),
        "username" => shape(64, "_-."),
        "format" => shape(64, "_-+."),
        // Checked by their own route.
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_asks_pastebin_for_what_it_could_have() {
        for (name, value) in [
            ("id", "rsu8m3eW"),
            ("username", "some_user-1.x"),
            ("format", "csharp"),
            ("format", "c_winapi"),
        ] {
            assert!(valid_param(name, value), "{value}");
        }
        for (name, value) in [
            ("id", ".env"),
            ("id", "wp-login.php"),
            ("id", "../login"),
            ("id", "a?b=c"),
            ("id", "a\"b"),
            ("id", ""),
            ("username", "../archive"),
            ("format", "a/b"),
            ("format", ".."),
        ] {
            assert!(!valid_param(name, value), "{value}");
        }
    }
}
