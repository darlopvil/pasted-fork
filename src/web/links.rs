use axum::{body::Body, http::Response};
use serde::Serialize;

use crate::web::{
    error::{self, Error},
    render::{create_html_response, safe_render_template},
};

/// A list of links taken from upstream, shown as direct links.
#[derive(Serialize)]
pub struct Links {
    /// Name of the upstream service, as shown to the user.
    pub service: &'static str,
    pub original_url: String,
    /// Only http(s) URLs: providers drop anything else.
    pub links: Vec<String>,
}

pub fn render(page: &Links) -> Response<Body> {
    safe_render_template("shared/links.html", page)
        .and_then(|html| create_html_response(html, 200))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_every_link_escaped() {
        let html = safe_render_template(
            "shared/links.html",
            &Links {
                service: "Example",
                original_url: "https://example.com/abc".to_string(),
                links: vec![
                    "https://a.example/1".to_string(),
                    "https://b.example/\"><script>".to_string(),
                ],
            },
        )
        .expect("template renders");
        assert!(html.contains("2 links from Example"));
        assert!(html.contains("href=\"https://a.example/1\""));
        assert!(!html.contains("<script>"));
        assert!(html.contains("href=\"https://example.com/abc\""));
    }
}
