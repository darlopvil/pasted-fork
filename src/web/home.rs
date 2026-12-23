//! The home page: a box to open here a link of any supported site.

use axum::{
    Router,
    body::Body,
    extract::Query,
    http::Response,
    response::{IntoResponse, Redirect},
    routing,
};
use serde::{Deserialize, Serialize};

use crate::{
    providers,
    web::{
        error::{self, Error},
        render::{create_html_response, safe_render_template},
    },
};

#[derive(Serialize)]
struct Home {
    url: String,
    error: Option<&'static str>,
}

#[derive(Deserialize)]
struct Open {
    #[serde(default)]
    url: String,
}

pub fn router() -> Router {
    Router::new()
        .route("/", routing::get(async || render(String::new(), None)))
        .route("/open", routing::get(open))
}

fn render(url: String, error: Option<&'static str>) -> Response<Body> {
    safe_render_template("home.html", &Home { url, error })
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

async fn open(Query(Open { url }): Query<Open>) -> Response<Body> {
    match local_address(&url) {
        Some(address) => Redirect::to(&address).into_response(),
        None => render(
            url,
            Some("That isn't the link of a paste from one of the supported sites."),
        ),
    }
}

/// Where a link opens here. Providers build the address out of parts they
/// have checked, so it can't lead out of this site.
fn local_address(link: &str) -> Option<String> {
    let link = link.trim();
    let rest = match link.split_once("://") {
        Some((scheme, rest))
            if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") =>
        {
            rest
        }
        Some(_) => return None,
        None => link,
    };
    let rest = rest.split(['?', '#']).next()?;
    let mut parts = rest.split('/');
    let host = parts.next()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let path: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    providers::open(host, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_the_links_of_every_site() {
        for (link, address) in [
            ("https://pastebin.com/rsu8m3eW", "/rsu8m3eW"),
            ("  http://www.Pastebin.com/rsu8m3eW/?x=1#L3 ", "/rsu8m3eW"),
            ("pastebin.com/rsu8m3eW", "/rsu8m3eW"),
            ("https://pastebin.com/raw/rsu8m3eW", "/raw/rsu8m3eW"),
            ("https://pastebin.com/clone/rsu8m3eW", "/rsu8m3eW"),
            ("https://pastebin.com/u/some_user", "/u/some_user"),
            ("https://pastebin.com/archive", "/archive"),
            ("https://pastebin.com/archive/csharp", "/archive/csharp"),
            ("https://controlc.com/9550a7d2", "/controlc/9550a7d2"),
            ("https://pastelink.net/313a72vk", "/pastelink/313a72vk"),
            (
                "https://www.keeplinks.org/p15/abc123",
                "/keeplinks/p15/abc123",
            ),
            ("https://rentry.co/some-entry", "/rentry/some-entry"),
            ("https://rentry.org/some_entry", "/rentry/some_entry"),
            ("https://telegra.ph/Title-12-08", "/telegraph/Title-12-08"),
            ("https://graph.org/Title-12-08", "/telegraph/Title-12-08"),
            ("https://te.legra.ph/Title-12-08", "/telegraph/Title-12-08"),
            ("https://justpaste.it/gc4kc", "/justpaste/gc4kc"),
            (
                "https://justpaste.it/ls/iozda/secret1",
                "/justpaste/ls/iozda/secret1",
            ),
            ("https://jpst.it/5mquW", "/jpst/5mquW"),
            ("https://pastes.io/some-paste", "/pastesio/some-paste"),
            ("https://pastee.dev/p/WVh8PP1R", "/pastee/WVh8PP1R"),
            ("https://paste.ee/p/WVh8PP1R", "/pastee/WVh8PP1R"),
        ] {
            assert_eq!(local_address(link).as_deref(), Some(address), "{link}");
        }
    }

    #[test]
    fn opens_nothing_else() {
        for link in [
            "",
            "hello",
            "https://pastebin.com",
            "https://pastebin.com/",
            "https://example.org/rsu8m3eW",
            "https://pastebin.com.example.org/rsu8m3eW",
            "https://pastebin.com@example.org/rsu8m3eW",
            "https://pastebin.com:8080/rsu8m3eW",
            "https://pastebin.com/../login",
            "https://pastebin.com/a%2Fb",
            "https://pastebin.com/one/two/three",
            "https://justpaste.it/ls/iozda",
            "https://keeplinks.org/abc123",
            "https://pastee.dev/WVh8PP1R",
            "javascript:alert(1)",
            "javascript://pastebin.com/rsu8m3eW",
            "//example.org",
        ] {
            assert_eq!(local_address(link), None, "{link}");
        }
    }

    #[tokio::test]
    async fn a_wrong_link_is_shown_again_as_text() {
        let url = "\"><script>alert(1)</script>".to_string();
        let page = open(Query(Open { url })).await;
        assert_eq!(page.status(), 200);
        let body = axum::body::to_bytes(page.into_body(), 1 << 20)
            .await
            .expect("body");
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("id=\"error\""));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script"));
    }
}
