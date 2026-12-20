//! The web UI, compiled into the binary from `ui/dist`.
//!
//! Build it with `npm --prefix ui ci && npm --prefix ui run build` before
//! `cargo build`. Without it the API still works and `/` explains what to do.

use axum::http::{StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};

#[derive(rust_embed::RustEmbed)]
#[folder = "$CARGO_MANIFEST_DIR/../../ui/dist"]
#[allow_missing = true]
struct Assets;

pub fn available() -> bool {
    Assets::get("index.html").is_some()
}

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    }
    let path = if path.is_empty() { "index.html" } else { path };
    match Assets::get(path).or_else(|| Assets::get("index.html")) {
        Some(file) => {
            let mime = mime_guess::from_path(path).first_or(mime_guess::mime::TEXT_HTML);
            ([(header::CONTENT_TYPE, mime.as_ref().to_owned())], file.data).into_response()
        }
        None => Html(
            "<h1>Weave</h1><p>The API is running at <code>/api/v1</code> and MCP at <code>/mcp</code>.</p>\
             <p>This build has no web UI. Run <code>npm --prefix ui ci &amp;&amp; npm --prefix ui run build</code>, \
             then rebuild Weave.</p>",
        )
        .into_response(),
    }
}
