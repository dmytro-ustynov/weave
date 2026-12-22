//! External control for Weave: a REST API and an MCP server over one
//! service layer ([`App`]), so people, programs and AI agents get the same
//! capabilities.

/// Git description of this checkout, or "unknown" in source archives.
pub const BUILD: &str = env!("WEAVE_BUILD");
/// Release version with source revision as SemVer build metadata.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+", env!("WEAVE_BUILD"));

pub mod app;
pub mod auth;
pub mod mcp;
pub mod openapi;
pub mod record;
pub mod rest;
pub mod schedule;
pub mod settings;
mod step_help;
pub mod tasks;
pub mod tls;
mod ui;
pub mod webhook;

pub use app::{App, AppConfig, AppError, DesktopHooks, FileEntry, FileRoot};

/// Build the HTTP router: REST under `/api/v1`, MCP (Streamable HTTP) at
/// `/mcp`, and the web UI at `/` when it was built into this binary.
pub fn router(app: App) -> axum::Router {
    routes(app, false)
}

fn routes(app: App, any_host: bool) -> axum::Router {
    rest::router(app.clone())
        .nest_service("/mcp", mcp::http_service(app, any_host))
        .fallback(ui::serve)
}

/// [`router`] behind the token and API keys: every API call needs one once
/// a token is set or any key exists, and keys only reach their scopes.
pub fn secured_router(app: App, token: Option<String>) -> axum::Router {
    let auth = auth::Auth {
        token,
        keys: app.keys(),
    };
    // The auth layer checks the Host header itself while no token or key
    // is set, so MCP may answer any host name once one is.
    routes(app, true).layer(axum::middleware::from_fn_with_state(auth, auth::layer))
}

/// True when this binary contains the web UI (`ui/dist` existed at build time).
pub fn has_ui() -> bool {
    ui::available()
}
