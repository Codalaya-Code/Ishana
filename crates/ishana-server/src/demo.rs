//! The demo page in `examples/demo`, for open mode.
//!
//! The server has to serve it, because it refuses pages that are not from
//! localhost, and browsers treat a page opened as a file as one of those.

use axum::Router;
use axum::http::header;
use axum::routing::get;

/// Lets the page load its own files and connect to this server, and nothing else.
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    connect-src 'self' ws://localhost:* ws://127.0.0.1:*; base-uri 'none'; \
    form-action 'none'; frame-ancestors 'none'";

macro_rules! file {
    ($name:literal, $kind:literal) => {
        get(async || {
            let headers = [
                (header::CONTENT_TYPE, concat!($kind, "; charset=utf-8")),
                (header::CONTENT_SECURITY_POLICY, POLICY),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-cache"),
            ];
            let text = include_str!(concat!("../../../examples/demo/", $name));
            (headers, text)
        })
    };
}

pub(crate) fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/demo", file!("index.html", "text/html"))
        .route("/demo/demo.js", file!("demo.js", "text/javascript"))
        .route("/demo/ishana.js", file!("ishana.js", "text/javascript"))
        .route("/demo/style.css", file!("style.css", "text/css"))
}
