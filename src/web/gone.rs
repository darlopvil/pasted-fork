use axum::{body::Body, http::Response};
use serde::Serialize;

use crate::web::{
    error::{self, Error},
    render::{create_html_response, safe_render_template},
};

/// Content the upstream service says doesn't exist (anymore): deleted by its
/// author, removed by the service, expired, or never existed. It is not a
/// failure of this frontend, so it gets its own page instead of the error one.
/// Each provider decides which upstream answer means "gone".
#[derive(Serialize)]
pub struct Gone {
    /// Name of the upstream service, as shown to the user.
    pub service: &'static str,
    /// What is gone, as shown to the user ("paste", "user"...).
    pub what: &'static str,
    pub original_url: String,
}

pub fn render(page: &Gone) -> Response<Body> {
    safe_render_template("shared/gone.html", page)
        .and_then(|html| create_html_response(html, 404))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page() -> Gone {
        Gone {
            service: "Example",
            what: "paste",
            original_url: "https://example.com/abc".to_string(),
        }
    }

    #[test]
    fn answers_404() {
        assert_eq!(render(&page()).status(), 404);
    }

    #[test]
    fn template_links_to_original_and_archive() {
        let html = safe_render_template("shared/gone.html", &page()).expect("template renders");
        assert!(html.contains("This paste is no longer available"));
        assert!(html.contains("href=\"https://example.com/abc\""));
        assert!(html.contains("href=\"https://web.archive.org/web/https://example.com/abc\""));
    }
}
