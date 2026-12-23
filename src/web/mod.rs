//! Pieces shared by every provider: error pages, rendering helpers, the home
//! page, the "can't be shown here" page, the media proxy, the about page, the
//! health check, security headers and static assets.

use axum::{Router, middleware};
use sled::Db;

use crate::providers;

pub mod about;
pub mod error;
pub mod gone;
mod health;
mod home;
pub mod links;
pub mod media;
pub mod paste;
mod public;
pub mod render;
pub mod rich;
pub mod security;
pub mod unsupported;
pub mod visitor;

pub fn router(db: Db) -> Result<Router, Box<dyn std::error::Error>> {
    Ok(providers::router(db)?
        .merge(home::router())
        .merge(about::router())
        .merge(media::router()?)
        .merge(health::router())
        .merge(public::get_router())
        .fallback(error::error_404)
        .layer(middleware::map_response(security::add_headers)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// Asks the whole site, as a browser would, and returns the raw answer.
    async fn ask(paths: &'static [&'static str]) -> Vec<String> {
        let db = sled::Config::new().temporary(true).open().expect("db");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let app = router(db).expect("router");
        tokio::spawn(async move { axum::serve(listener, app).await });
        tokio::task::spawn_blocking(move || {
            paths
                .iter()
                .map(|path| {
                    let mut stream = std::net::TcpStream::connect(address).expect("connect");
                    let request =
                        format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
                    stream.write_all(request.as_bytes()).expect("write");
                    let mut answer = Vec::new();
                    stream.read_to_end(&mut answer).expect("read");
                    String::from_utf8_lossy(&answer).into_owned()
                })
                .collect()
        })
        .await
        .expect("answers")
    }

    #[tokio::test]
    async fn every_answer_has_the_security_headers() {
        for answer in ask(&["/", "/about", "/healthz", "/robots.txt", "/nothing/here"]).await {
            assert!(answer.contains("content-security-policy: default-src 'none'"));
            assert!(answer.contains("x-content-type-options: nosniff"));
            assert!(answer.contains("referrer-policy: same-origin"));
        }
    }

    #[tokio::test]
    async fn what_pastebin_cant_have_is_answered_here() {
        for answer in ask(&[
            "/.env",
            "/wp-login.php",
            "/raw/..%2Flogin",
            "/u/..",
            "/archive/a%2Fb",
        ])
        .await
        {
            assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
            assert!(answer.contains("Page not found"));
        }
    }
}
