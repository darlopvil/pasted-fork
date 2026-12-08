//! rentry.co (and rentry.org): `rentry.co/{id}` maps to `/rentry/{id}`.
//!
//! Entries are markdown rendered by rentry. Its HTML is rebuilt as safe HTML
//! (see [`rich`](crate::web::rich)), keeping headings, lists, tables, code,
//! notes and centred text, with links kept as direct links and images going
//! through the media proxy. Page styles from rentry's metadata (fonts,
//! colours, backgrounds) are dropped on purpose.
//!
//! Entries with a content warning are first shown as the warning. rentry
//! only sends the entry after its "Continue" form, a plain POST with a CSRF
//! token, so continuing here sends that form from a throwaway session.

mod page;

use axum::{
    Router,
    body::Body,
    extract::{Path, Query, State},
    http::Response,
    routing,
};
use serde::{Deserialize, Serialize};

use crate::{
    client::{Client, ClientError, Reply, Session},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        render::{create_html_response, safe_render_template},
    },
};
use page::{Entry, Page, Warning};

const SERVICE: &str = "rentry";
const ORIGIN: &str = "https://rentry.co";

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .route("/rentry/{id}", routing::get(view))
        .with_state(Client::for_provider("rentry")?))
}

fn valid_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn upstream(id: &str) -> String {
    format!("{ORIGIN}/{id}")
}

fn local(id: &str) -> String {
    format!("/rentry/{id}")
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
        "rentry answered with a page this frontend doesn't understand".to_string(),
        ErrorSource::Upstream,
    ))
}

fn upstream_error(err: ClientError, id: &str) -> Response<Body> {
    if err.is_not_found() {
        gone::render(&Gone {
            service: SERVICE,
            what: "entry",
            original_url: upstream(id),
        })
    } else {
        error::construct_error(err)
    }
}

fn render<T: Serialize>(template: &str, page: &T) -> Response<Body> {
    safe_render_template(template, page)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

#[derive(Serialize)]
struct EntryPage {
    title: String,
    meta: Vec<String>,
    /// Safe HTML, rebuilt from rentry's.
    body: String,
    warning: Option<String>,
    original_url: String,
}

#[derive(Serialize)]
struct WarningPage {
    title: String,
    kinds: Vec<String>,
    description: Option<String>,
    link: String,
    original_url: String,
}

/// The author's warning in one line, shown above the entry.
fn warning_line(warning: &Warning) -> String {
    let mut line = warning.kinds.join(", ");
    if let Some(description) = &warning.description {
        if !line.is_empty() {
            line.push_str(": ");
        }
        line.push_str(description);
    }
    line
}

#[derive(Deserialize)]
struct ViewQuery {
    #[serde(rename = "continue")]
    proceed: Option<String>,
}

async fn view(
    State(client): State<Client>,
    Path(id): Path<String>,
    Query(query): Query<ViewQuery>,
) -> Response<Body> {
    if !valid_id(&id) {
        return not_found();
    }
    let session = client.session(Vec::new());
    let reply = match session.get(&upstream(&id)).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, &id),
    };
    if reply.is_redirect() {
        return unexpected();
    }

    match page::parse(&reply.text(), false) {
        Page::Entry(entry) => show(entry, None, &id),
        Page::Warning(warning) if query.proceed.is_some() => proceed(&session, warning, &id).await,
        Page::Warning(warning) => render(
            "rentry/warning.html",
            &WarningPage {
                title: "Content warning".to_string(),
                kinds: warning.kinds,
                description: warning.description,
                link: local(&id),
                original_url: upstream(&id),
            },
        ),
        Page::Other => unexpected(),
    }
}

/// Sends rentry's "Continue" form, with the token and cookie it just gave.
async fn proceed(session: &Session, warning: Warning, id: &str) -> Response<Body> {
    let Some(csrf) = warning.csrf.clone() else {
        return unexpected();
    };
    let url = upstream(id);
    let form = vec![("csrfmiddlewaretoken".to_string(), csrf)];
    // Django checks where a form comes from.
    let headers = vec![
        ("Referer".to_string(), url.clone()),
        ("Origin".to_string(), ORIGIN.to_string()),
    ];
    let reply: Reply = match session.post_form_with_headers(&url, form, headers).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, id),
    };
    match page::parse(&reply.text(), true) {
        Page::Entry(entry) => show(entry, Some(warning_line(&warning)), id),
        Page::Warning(_) | Page::Other => unexpected(),
    }
}

fn show(entry: Entry, warning: Option<String>, id: &str) -> Response<Body> {
    render(
        "rentry/entry.html",
        &EntryPage {
            title: entry.title,
            meta: entry.meta,
            body: entry.body,
            warning,
            original_url: upstream(id),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        for id in ["a6eyvicp", "7fb3gg27", "my-guide_2"] {
            assert!(valid_id(id), "{id}");
        }
        for id in ["", "a.b", "../x", "a/b", "a b", &"a".repeat(101)] {
            assert!(!valid_id(id), "{id}");
        }
    }

    #[test]
    fn entry_page_renders_body_as_html_and_the_rest_escaped() {
        let html = safe_render_template(
            "rentry/entry.html",
            &EntryPage {
                title: "<T>".to_string(),
                meta: vec!["Views: 1".to_string()],
                body: "<h1 id=\"r-x\">X</h1>".to_string(),
                warning: Some("Sensitive Content: <b>careful</b>".to_string()),
                original_url: "https://rentry.co/abc".to_string(),
            },
        )
        .expect("template renders");
        assert!(html.contains("&lt;T&gt;"));
        assert!(html.contains("<h1 id=\"r-x\">X</h1>"));
        assert!(html.contains("Sensitive Content: &lt;b&gt;careful&lt;/b&gt;"));
        assert!(html.contains("href=\"https://rentry.co/abc\""));
    }

    #[test]
    fn warning_page_continues_on_this_site() {
        let html = safe_render_template(
            "rentry/warning.html",
            &WarningPage {
                title: "Content warning".to_string(),
                kinds: vec!["Sensitive Content".to_string()],
                description: Some("Aviso".to_string()),
                link: local("abc"),
                original_url: upstream("abc"),
            },
        )
        .expect("template renders");
        assert!(html.contains("action=\"/rentry/abc\""));
        assert!(html.contains("name=\"continue\""));
        assert!(html.contains("Sensitive Content"));
        assert!(html.contains("Aviso"));
    }
}
