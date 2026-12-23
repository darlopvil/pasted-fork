//! pastee.dev (formerly paste.ee): `pastee.dev/p/{id}` and `paste.ee/p/{id}`
//! map to `/pastee/{id}`.
//!
//! Its API lists a paste's sections and each section's text comes from its
//! raw address, as on the site. Reading the API counts as a view, as opening
//! the paste on the site does; pastes set to expire after some views are
//! used up the same way. Encrypted pastes are decrypted in the browser with
//! a key that never leaves it, so they can't be shown.

mod page;

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::Response,
    routing,
};

use crate::{
    client::{Client, ClientError},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        rich::{self, RichPage},
        unsupported::{self, Unsupported},
    },
};

const SERVICE: &str = "Pastee";
const ORIGIN: &str = "https://pastee.dev";
const API: &str = "https://api.pastee.dev";

/// Sections read from one paste, at most; the site allows five.
const MAX_SECTIONS: usize = 20;

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .route("/pastee/{id}", routing::get(view))
        .with_state(Client::for_provider("pastee")?))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    match path {
        ["p", id] if matches!(host, "pastee.dev" | "paste.ee") && valid_id(id) => {
            Some(format!("/pastee/{id}"))
        }
        _ => None,
    }
}

fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn upstream(id: &str) -> String {
    format!("{ORIGIN}/p/{id}")
}

fn not_found() -> Response<Body> {
    error::render_error(Error::new(
        404,
        "Page not found".to_string(),
        ErrorSource::Internal,
    ))
}

fn unexpected() -> Response<Body> {
    error::render_error(Error::new(
        502,
        "Pastee answered with something this frontend doesn't understand".to_string(),
        ErrorSource::Upstream,
    ))
}

fn upstream_error(err: ClientError, id: &str) -> Response<Body> {
    if err.is_not_found() {
        gone::render(&Gone {
            service: SERVICE,
            what: "paste",
            original_url: upstream(id),
        })
    } else {
        error::construct_error(err)
    }
}

async fn view(State(client): State<Client>, Path(id): Path<String>) -> Response<Body> {
    if !valid_id(&id) {
        return not_found();
    }
    let session = client.session(Vec::new());
    let reply = match session.get_json(&format!("{API}/web/pastes/{id}")).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, &id),
    };
    let Some(data) = page::parse(&reply.body) else {
        return unexpected();
    };
    if data.encrypted {
        return unsupported::render(&Unsupported {
            service: SERVICE,
            reason: "It is encrypted, and Pastee decrypts it in the browser with a key that \
                     never reaches any server."
                .to_string(),
            original_url: upstream(&id),
        });
    }
    if data.sections.len() > MAX_SECTIONS {
        return unexpected();
    }
    let mut texts = Vec::with_capacity(data.sections.len());
    for section in &data.sections {
        let url = format!("{ORIGIN}/r/{id}/{}", section.id);
        match session.get(&url).await {
            Ok(reply) if !reply.is_redirect() => texts.push(reply.text()),
            Ok(_) => return unexpected(),
            Err(err) => return upstream_error(err, &id),
        }
    }
    let paste = page::build(&id, &data, &texts);
    rich::render(&RichPage {
        service: SERVICE,
        title: paste.title,
        show_title: true,
        author: None,
        meta: paste.meta,
        warning: None,
        body: paste.body,
        original_url: upstream(&id),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        for id in ["WVh8PP1R", "6A5sgyPB", "a"] {
            assert!(valid_id(id), "{id}");
        }
        for id in ["", "a-b", "a.b", "../x", "a/b", &"a".repeat(33)] {
            assert!(!valid_id(id), "{id}");
        }
    }
}
