//! The media proxy: images and videos in upstream content are shown through
//! this site, so the visitor's browser never talks to third parties.
//!
//! As in the other frontends of this kind, it only serves `https` images and
//! videos (up to 10 MB) from an exact list of known hosts, without ports or credentials, and
//! follows up to 3 redirects without leaving those hosts. Media from any
//! other host is shown as a link and never loaded on its own. Nothing is
//! cached on the server; browsers may keep images for 7 days.

use axum::{
    Router,
    body::Body,
    extract::{Query, State},
    http::{Response, StatusCode, header},
    response::IntoResponse,
    routing,
};
use serde::Deserialize;
use ureq::http::Uri;

use crate::{client::Client, web::security};

/// Hosts the proxy serves images from.
const HOSTS: &[&str] = &[
    "cdn.discordapp.com",
    "files.catbox.moe",
    "graph.org",
    "i.ibb.co",
    "i.imgur.com",
    "i.postimg.cc",
    "i.redd.it",
    "jpcdn.it",
    "media.discordapp.net",
    "pastes-io-attachments.s3.us-west-004.backblazeb2.com",
    "raw.githubusercontent.com",
    "te.legra.ph",
    "telegra.ph",
    "upload.wikimedia.org",
    "user-images.githubusercontent.com",
];

const MAX_REDIRECTS: usize = 3;

/// The `https` form of `url` if the proxy may fetch it.
fn allowed(url: &str) -> Option<String> {
    let url = url.trim();
    let url = match url.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => url.to_string(),
    };
    let uri: Uri = url.parse().ok()?;
    let authority = uri.authority()?;
    let ok = uri.scheme_str() == Some("https")
        && authority.port().is_none()
        && !authority.as_str().contains('@')
        && HOSTS.contains(&authority.host().to_ascii_lowercase().as_str());
    ok.then_some(url)
}

/// This site's address for an image, or `None` when it can't go through the
/// proxy and should be shown as a link instead.
pub fn proxied(url: &str) -> Option<String> {
    allowed(url).map(|url| format!("/proxy?url={}", encode(&url)))
}

fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .route("/proxy", routing::get(proxy))
        .with_state(Client::for_provider("media")?))
}

#[derive(Deserialize)]
struct ProxyQuery {
    url: String,
}

fn refuse(status: StatusCode) -> Response<Body> {
    (status, status.canonical_reason().unwrap_or_default()).into_response()
}

async fn proxy(State(client): State<Client>, Query(query): Query<ProxyQuery>) -> Response<Body> {
    let Some(mut url) = allowed(&query.url) else {
        return refuse(StatusCode::FORBIDDEN);
    };
    for _ in 0..=MAX_REDIRECTS {
        // A fresh session, so no cookie is shared between visitors.
        let reply = match client.session(Vec::new()).get(&url).await {
            Ok(reply) => reply,
            Err(err) if err.is_not_found() => return refuse(StatusCode::NOT_FOUND),
            Err(_) => return refuse(StatusCode::BAD_GATEWAY),
        };
        if reply.is_redirect() {
            let next = reply.location.as_deref().unwrap_or_default();
            let next = match next.strip_prefix('/') {
                Some(path) if !path.starts_with('/') => {
                    let uri: Uri = url.parse().expect("checked");
                    format!("https://{}/{path}", uri.authority().expect("checked"))
                }
                _ => next.to_string(),
            };
            match allowed(&next) {
                Some(next) => url = next,
                None => return refuse(StatusCode::FORBIDDEN),
            }
            continue;
        }
        let Some(content_type) = reply.content_type.filter(|content_type| {
            security::is_media(content_type, "image/") || security::is_media(content_type, "video/")
        }) else {
            return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        };
        return (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, "public, max-age=604800".to_string()),
            ],
            [(header::CONTENT_SECURITY_POLICY, security::MEDIA)],
            reply.body,
        )
            .into_response();
    }
    refuse(StatusCode::BAD_GATEWAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_from_known_hosts() {
        assert_eq!(
            allowed("https://upload.wikimedia.org/a.png").as_deref(),
            Some("https://upload.wikimedia.org/a.png")
        );
        assert_eq!(
            allowed("http://i.imgur.com/x.jpg").as_deref(),
            Some("https://i.imgur.com/x.jpg")
        );
        for url in [
            "https://example.com/a.png",
            "https://i.imgur.com:8443/x.jpg",
            "https://user@i.imgur.com/x.jpg",
            "https://i.imgur.com.evil.example/x.jpg",
            "ftp://i.imgur.com/x.jpg",
            "javascript:alert(1)",
            "/relative.png",
            "https://127.0.0.1/x.png",
        ] {
            assert_eq!(allowed(url), None, "{url}");
        }
    }

    #[test]
    fn proxied_addresses_are_encoded() {
        assert_eq!(
            proxied("https://i.imgur.com/a%20b.png?x=1&y=2").as_deref(),
            Some("/proxy?url=https%3A%2F%2Fi.imgur.com%2Fa%2520b.png%3Fx%3D1%26y%3D2")
        );
        assert_eq!(proxied("https://example.com/a.png"), None);
    }
}
