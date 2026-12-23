//! JustPaste: `justpaste.it/{path}` maps to `/justpaste/{path}`, the secret
//! links of private articles (`justpaste.it/ls/{path}/{secret}`) to
//! `/justpaste/ls/{path}/{secret}`, and its short links, `jpst.it/{code}`,
//! to `/jpst/{code}`.
//!
//! Articles are HTML, rebuilt as safe HTML with the shared allow-list (see
//! [`rich`](crate::web::rich)). Links that JustPaste wraps in its
//! `/redirect/` go straight to their target, and images on its CDN go
//! through the media proxy.
//!
//! JustPaste leaves some articles out of the page and its scripts fetch
//! them from its `article-dynamic` API, as done here too. Articles deleted
//! once read are first shown as a notice, and only read (so deleted) when
//! the visitor asks with a POST, so link previews and monitors never use
//! them up. Articles behind its CAPTCHA (with a proof of work computed by
//! JavaScript) or a password (decrypted by JavaScript) can't be shown.

mod page;

use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::Response,
    response::{IntoResponse, Redirect},
    routing,
};
use serde::{Deserialize, Serialize};

use crate::{
    client::{Client, ClientError},
    web::{
        error::{self, Error, ErrorSource},
        gone::{self, Gone},
        render::{create_html_response, safe_render_template},
        rich::{self, Author, RichPage},
        unsupported::{self, Unsupported},
    },
};
use page::Article;

const SERVICE: &str = "JustPaste";
const ORIGIN: &str = "https://justpaste.it";
const SHORT: &str = "https://jpst.it";

pub fn router() -> Result<Router, Box<dyn std::error::Error>> {
    Ok(Router::new()
        .route("/justpaste/{path}", routing::get(view).post(read))
        .route(
            "/justpaste/ls/{path}/{secret}",
            routing::get(view_shared).post(read_shared),
        )
        .route("/jpst/{code}", routing::get(short))
        .with_state(Client::for_provider("justpaste")?))
}

/// Where a link of this site opens here.
pub fn open(host: &str, path: &[&str]) -> Option<String> {
    match (host, path) {
        ("jpst.it", [code]) if valid_code(code) => Some(format!("/jpst/{code}")),
        ("justpaste.it", [_] | ["ls", _, _]) => {
            let key = path.join("/");
            valid_key(&key).then(|| local(&key))
        }
        _ => None,
    }
}

fn valid_path(path: &str) -> bool {
    (1..=64).contains(&path.len())
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// An article's path on JustPaste: `{path}`, or `ls/{path}/{secret}`.
fn valid_key(key: &str) -> bool {
    match key.strip_prefix("ls/").map(|rest| rest.split_once('/')) {
        Some(Some((path, secret))) => valid_path(path) && valid_code(secret),
        Some(None) => false,
        None => valid_path(key),
    }
}

fn valid_code(code: &str) -> bool {
    (1..=32).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn upstream(path: &str) -> String {
    format!("{ORIGIN}/{path}")
}

fn local(path: &str) -> String {
    format!("/justpaste/{path}")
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
        "JustPaste answered with a page this frontend doesn't understand".to_string(),
        ErrorSource::Upstream,
    ))
}

fn gone(what: &'static str, original_url: String) -> Response<Body> {
    gone::render(&Gone {
        service: SERVICE,
        what,
        original_url,
    })
}

fn upstream_error(err: ClientError, path: &str) -> Response<Body> {
    if err.is_not_found() {
        gone("article", upstream(path))
    } else if matches!(err, ClientError::UreqError(ureq::Error::StatusCode(403))) {
        unsupported::render(&Unsupported {
            service: SERVICE,
            reason: "It is private: only its author, and those given its private link, can \
                     read it."
                .to_string(),
            original_url: upstream(path),
        })
    } else {
        error::construct_error(err)
    }
}

fn password_protected(path: &str) -> Response<Body> {
    unsupported::render(&Unsupported {
        service: SERVICE,
        reason: "It is protected with a password, and JustPaste decrypts it with JavaScript."
            .to_string(),
        original_url: upstream(path),
    })
}

/// Gets the article's page.
async fn fetch(client: &Client, path: &str) -> Result<Article, Response<Body>> {
    let reply = match client.session(Vec::new()).get(&upstream(path)).await {
        Ok(reply) => reply,
        Err(err) => return Err(upstream_error(err, path)),
    };
    if reply.is_redirect() {
        return Err(unexpected());
    }
    page::parse(&reply.text()).ok_or_else(unexpected)
}

/// Articles that can't be shown here, and why.
fn blocked(article: &Article, path: &str) -> Option<Response<Body>> {
    let state = &article.state;
    if state.is_expired == Some(true) || state.is_in_trash == Some(true) {
        return Some(gone("article", upstream(path)));
    }
    if state.is_captcha_required == Some(true) {
        return Some(unsupported::render(&Unsupported {
            service: SERVICE,
            reason: "Its author asks visitors to solve JustPaste's CAPTCHA, which needs \
                     JavaScript."
                .to_string(),
            original_url: upstream(path),
        }));
    }
    if state.is_password_protected == Some(true) {
        return Some(password_protected(path));
    }
    None
}

#[derive(Serialize)]
struct ReadPage {
    title: String,
    meta: Vec<String>,
    link: String,
    original_url: String,
}

async fn view(State(client): State<Client>, Path(path): Path<String>) -> Response<Body> {
    if !valid_path(&path) {
        return not_found();
    }
    show_article(&client, &path).await
}

async fn view_shared(
    State(client): State<Client>,
    Path((path, secret)): Path<(String, String)>,
) -> Response<Body> {
    let key = format!("ls/{path}/{secret}");
    if !valid_key(&key) {
        return not_found();
    }
    show_article(&client, &key).await
}

async fn show_article(client: &Client, path: &str) -> Response<Body> {
    let article = match fetch(client, path).await {
        Ok(article) => article,
        Err(response) => return response,
    };
    if let Some(response) = blocked(&article, path) {
        return response;
    }
    if article.state.expire_after_read == Some(true) {
        let page = ReadPage {
            meta: page::meta(&article.state),
            title: article.title,
            link: local(path),
            original_url: upstream(path),
        };
        return safe_render_template("justpaste/read.html", &page)
            .and_then(|html| create_html_response(html, 200))
            .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)));
    }
    match article.body.clone() {
        Some(body) => show(article, body, path),
        None => dynamic(client, article, path).await,
    }
}

/// Reads an article from JustPaste's API, which uses up the ones deleted
/// once read.
async fn read(State(client): State<Client>, Path(path): Path<String>) -> Response<Body> {
    if !valid_path(&path) {
        return not_found();
    }
    read_article(&client, &path).await
}

async fn read_shared(
    State(client): State<Client>,
    Path((path, secret)): Path<(String, String)>,
) -> Response<Body> {
    let key = format!("ls/{path}/{secret}");
    if !valid_key(&key) {
        return not_found();
    }
    read_article(&client, &key).await
}

async fn read_article(client: &Client, path: &str) -> Response<Body> {
    let article = match fetch(client, path).await {
        Ok(article) => article,
        Err(response) => return response,
    };
    if let Some(response) = blocked(&article, path) {
        return response;
    }
    dynamic(client, article, path).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dynamic {
    action: Option<String>,
    article_content: Option<String>,
}

async fn dynamic(client: &Client, article: Article, path: &str) -> Response<Body> {
    let Some(id) = article.id else {
        return unexpected();
    };
    let url = format!("{ORIGIN}/api/v1/article-dynamic");
    let mut body = serde_json::json!({ "articleId": id });
    if let Some(secret) = &article.state.link_sharing_secret {
        body["linkSharingSecret"] = secret.clone().into();
    }
    let body = body.to_string();
    let reply = match client.session(Vec::new()).post_json(&url, body).await {
        Ok(reply) => reply,
        Err(err) => return upstream_error(err, path),
    };
    let Ok(answer) = serde_json::from_slice::<Dynamic>(&reply.body) else {
        return unexpected();
    };
    match (answer.action.as_deref(), answer.article_content) {
        (Some("display"), Some(content)) => show(article, page::clean_fragment(&content), path),
        (Some("expired"), _) => gone("article", upstream(path)),
        (Some("passwordRequired"), _) => password_protected(path),
        _ => unexpected(),
    }
}

fn show(article: Article, body: String, path: &str) -> Response<Body> {
    rich::render(&RichPage {
        service: SERVICE,
        meta: page::meta(&article.state),
        title: article.title,
        show_title: true,
        author: page::author(&article.state).map(|(name, url)| Author { name, url }),
        warning: None,
        body,
        original_url: upstream(path),
    })
}

/// Where a `jpst.it` short link points to, as an address on this site.
fn short_target(location: &str) -> Option<String> {
    page::article_key(location).map(|key| local(&key))
}

async fn short(State(client): State<Client>, Path(code): Path<String>) -> Response<Body> {
    if !valid_code(&code) {
        return not_found();
    }
    let original_url = format!("{SHORT}/{code}");
    let reply = match client.session(Vec::new()).get(&original_url).await {
        Ok(reply) => reply,
        Err(err) if err.is_not_found() => return gone("short link", original_url),
        Err(err) => return error::construct_error(err),
    };
    match reply.location.as_deref().filter(|_| reply.is_redirect()) {
        Some(location) => match short_target(location) {
            Some(target) => Redirect::to(&target).into_response(),
            None => unexpected(),
        },
        None => gone("short link", original_url),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_codes() {
        for path in ["gc4kc", "prueba-pasted-1210", "a_b"] {
            assert!(valid_path(path), "{path}");
        }
        for path in ["", "a.b", "../x", "a/b", "a b", "a?b", &"a".repeat(65)] {
            assert!(!valid_path(path), "{path}");
        }
        assert!(valid_code("5mqw-"));
        assert!(!valid_code("a/b"));
        assert!(valid_key("ls/abcde/examplesecret123"));
        for key in ["ls/abcde", "ls/a/b/c", "ls//x", "a/b"] {
            assert!(!valid_key(key), "{key}");
        }
    }

    #[test]
    fn short_links() {
        assert_eq!(
            short_target("https://justpaste.it/gc4kc").as_deref(),
            Some("/justpaste/gc4kc")
        );
        assert_eq!(short_target("https://example.com/gc4kc"), None);
        assert_eq!(short_target("/gc4kc"), None);
    }

    #[test]
    fn read_page_escapes_and_posts_back() {
        let html = safe_render_template(
            "justpaste/read.html",
            &ReadPage {
                title: "<T>".to_string(),
                meta: vec!["Views: 1".to_string()],
                link: local("abc"),
                original_url: upstream("abc"),
            },
        )
        .expect("template renders");
        assert!(html.contains("&lt;T&gt;"));
        assert!(html.contains(r#"<form method="post" action="/justpaste/abc">"#));
        assert!(html.contains("Views: 1"));
        assert!(html.contains(r#"href="https://justpaste.it/abc""#));
    }
}
