//! Security headers for every answer, and the stricter policy of relayed
//! media.

use axum::{
    body::Body,
    http::{HeaderName, HeaderValue, Response, header},
};

/// What a page of this site may do: show its own images, videos and styles,
/// and send its own forms. No scripts, and nothing from anywhere else, so
/// even markup that slipped through could do nothing. Only this site may
/// frame it.
const PAGE: HeaderValue = HeaderValue::from_static(
    "default-src 'none'; img-src 'self'; media-src 'self'; style-src 'unsafe-inline'; \
     manifest-src 'self'; frame-src 'self'; form-action 'self'; base-uri 'none'; \
     frame-ancestors 'self'",
);

/// The same for pages made to be framed by other sites.
pub const EMBEDDED: HeaderValue = HeaderValue::from_static(
    "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; form-action 'none'; \
     base-uri 'none'",
);

/// Media relayed from other sites. An SVG image opened on its own is a
/// document that can carry scripts, which would run as this site's.
pub const MEDIA: HeaderValue =
    HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox");

/// Adds the headers an answer doesn't set itself.
pub async fn add_headers(mut response: Response<Body>) -> Response<Body> {
    let defaults: [(HeaderName, HeaderValue); 3] = [
        (header::CONTENT_SECURITY_POLICY, PAGE),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
        (
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        ),
    ];
    for (name, value) in defaults {
        response.headers_mut().entry(name).or_insert(value);
    }
    response
}

/// Whether relayed content really is of this kind (`image/`, `video/`...).
/// A list of types is refused: browsers go by the last one.
pub fn is_media(content_type: &str, kind: &str) -> bool {
    content_type.to_ascii_lowercase().starts_with(kind) && !content_type.contains(',')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pages_get_the_strict_policy_and_media_keeps_its_own() {
        let page = add_headers(Response::new(Body::empty())).await;
        let policy = page.headers()["content-security-policy"]
            .to_str()
            .expect("text");
        assert!(policy.starts_with("default-src 'none'"));
        assert!(!policy.contains("script-src"));
        assert_eq!(page.headers()["x-content-type-options"], "nosniff");

        let mut media = Response::new(Body::empty());
        media
            .headers_mut()
            .insert(header::CONTENT_SECURITY_POLICY, MEDIA);
        let media = add_headers(media).await;
        assert_eq!(media.headers()["content-security-policy"], MEDIA);
        assert!(MEDIA.to_str().expect("text").contains("sandbox"));
    }

    #[test]
    fn only_one_media_type() {
        assert!(is_media("image/png", "image/"));
        assert!(is_media("Image/SVG+xml; charset=utf-8", "image/"));
        assert!(!is_media("text/html", "image/"));
        assert!(!is_media("image/png, text/html", "image/"));
    }
}
