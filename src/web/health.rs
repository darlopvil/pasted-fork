//! `/healthz`: answers "ok" while the server is up, without asking any
//! upstream site, so monitors and Docker's health check don't depend on (or
//! add load to) the sites this frontend reads.

use axum::{Router, body::Body, http::Response, routing};

pub fn router() -> Router {
    Router::new().route("/healthz", routing::get(healthz))
}

async fn healthz() -> Response<Body> {
    Response::builder()
        .status(200)
        .header("Content-Type", "text/plain; charset=utf-8")
        .header("Cache-Control", "no-store")
        .body(Body::from("ok\n"))
        .unwrap_or_else(|_| Response::new(Body::from("ok\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn says_ok_and_isnt_cached() {
        let response = healthz().await;
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body = axum::body::to_bytes(response.into_body(), 64)
            .await
            .expect("body");
        assert_eq!(&body[..], b"ok\n");
    }
}
