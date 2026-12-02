use axum::{body::Body, http::Response};
use tera::Context;

use crate::{templates::TEMPLATES, web::error::AppError};

/// Renders a template with any serialisable context.
pub fn safe_render_template<T: serde::Serialize>(
    template_name: &str,
    context: &T,
) -> Result<String, AppError> {
    let ctx = Context::from_serialize(context).map_err(AppError::Template)?;
    TEMPLATES
        .render(template_name, &ctx)
        .map_err(AppError::Template)
}

/// Builds an HTML response with the given status.
pub fn create_html_response(content: String, status: u16) -> Result<Response<Body>, AppError> {
    Response::builder()
        .status(status)
        .header("Content-Type", "text/html")
        .body(Body::from(content))
        .map_err(|e| AppError::Server(format!("Failed to build response: {}", e)))
}
