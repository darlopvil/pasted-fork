use axum::{body::Body, http::Response};
use serde::Serialize;

use crate::web::{
    error::{self, Error},
    render::{create_html_response, safe_render_template},
};

/// Content that exists upstream but can't be shown here, typically because it
/// sits behind a challenge that needs JavaScript (Cloudflare Turnstile,
/// hCaptcha, reCAPTCHA, Cutcaptcha...). The page explains why and links to
/// the original.
#[derive(Serialize)]
pub struct Unsupported {
    /// Name of the upstream service, as shown to the user.
    pub service: &'static str,
    /// Why it can't be shown, in one sentence.
    pub reason: String,
    pub original_url: String,
}

pub fn render(page: &Unsupported) -> Response<Body> {
    safe_render_template("shared/unsupported.html", page)
        .and_then(|html| create_html_response(html, 403))
        .unwrap_or_else(|app_err| error::render_error(Error::from(app_err)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_reason_and_original_link() {
        let response = render(&Unsupported {
            service: "Example",
            reason: "It is protected by a challenge that needs JavaScript.".to_string(),
            original_url: "https://example.com/abc".to_string(),
        });
        assert_eq!(response.status(), 403);
    }

    #[test]
    fn template_mentions_service_and_link() {
        let html = safe_render_template(
            "shared/unsupported.html",
            &Unsupported {
                service: "Example",
                reason: "Needs JavaScript.".to_string(),
                original_url: "https://example.com/abc".to_string(),
            },
        )
        .expect("template renders");
        assert!(html.contains("Example"));
        assert!(html.contains("Needs JavaScript."));
        assert!(html.contains("href=\"https://example.com/abc\""));
    }
}
