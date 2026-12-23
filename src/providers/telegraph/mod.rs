//! Telegraph: `telegra.ph/{path}`, and its aliases `graph.org` and
//! `te.legra.ph`, map to `/telegraph/{path}`.
//!
//! Pages come from Telegraph's public API, which needs no token. The
//! content tree is rebuilt as safe HTML with the shared allow-list (see
//! [`rich`](crate::web::rich)): Telegraph files go through the media proxy,
//! videos only load when played, and embeds (YouTube, Vimeo...) become links
//! to the original.

mod page;

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::Response,
    routing,
};

use crate::{
    client::Client,
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        rich::{self, Author, RichPage},
    },
};
use page::Parsed;

const SERVICE: &str = "Telegraph";
const ORIGIN: &str = "https://telegra.ph";
const API: &str = "https://api.telegra.ph";

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .route("/telegraph/{path}", routing::get(view))
        .with_state(Client::for_provider("telegraph")?))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    match path {
        [page]
            if matches!(host, "telegra.ph" | "graph.org" | "te.legra.ph") && valid_path(page) =>
        {
            Some(format!("/telegraph/{page}"))
        }
        _ => None,
    }
}

fn valid_path(path: &str) -> bool {
    (1..=255).contains(&path.len())
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn upstream(path: &str) -> String {
    format!("{ORIGIN}/{path}")
}

fn not_found() -> Response<Body> {
    error::render_error(Error::new(
        404,
        "Page not found".to_string(),
        ErrorSource::Internal,
    ))
}

async fn view(State(client): State<Client>, Path(path): Path<String>) -> Response<Body> {
    if !valid_path(&path) {
        return not_found();
    }
    let url = format!("{API}/getPage/{path}?return_content=true");
    let reply = match client.session(Vec::new()).get(&url).await {
        Ok(reply) => reply,
        Err(err) => return error::construct_error(err),
    };
    match page::parse(&reply.text()) {
        Parsed::Page(page) => {
            let meta = page
                .views
                .map(|views| vec![format!("Views: {views}")])
                .unwrap_or_default();
            rich::render(&RichPage {
                service: SERVICE,
                title: page.title,
                show_title: true,
                author: page.author_name.map(|name| Author {
                    name,
                    url: page.author_url,
                }),
                meta,
                warning: None,
                body: page.body,
                original_url: upstream(&path),
            })
        }
        Parsed::NotFound => gone::render(&Gone {
            service: SERVICE,
            what: "page",
            original_url: upstream(&path),
        }),
        Parsed::Error(reason) => error::render_error(Error::new(
            502,
            format!("Telegraph answered with an error: {reason}"),
            ErrorSource::Upstream,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        for path in ["Prueba-Pasted-Telegraph-12-08", "Sample-Page-12-15", "a_b"] {
            assert!(valid_path(path), "{path}");
        }
        for path in ["", "a.b", "../x", "a/b", "a b", "a?b", &"a".repeat(256)] {
            assert!(!valid_path(path), "{path}");
        }
    }
}
