//! Browser control for Weave.
//!
//! The rest of the engine only sees the [`BrowserDriver`] trait. The first
//! implementation, [`ChromeDriver`], drives a real Chrome or Chromium over the
//! DevTools Protocol using the `chromey` crate. A patched-Chromium backend can
//! be added later behind the same trait without touching scenarios.

mod chrome;
pub mod geo;
pub mod human;
pub mod install;
mod target;

use std::path::{Path, PathBuf};

use serde_json::Value;

pub use chrome::ChromeDriver;
pub use target::{Locator, Target};

/// Where a drag ends.
#[derive(Debug, Clone, PartialEq)]
pub enum DragTo {
    /// The middle of another element.
    Target(Target),
    /// Pixels from where the drag started.
    Offset(f64, f64),
}

/// Formats for saving the current page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveFormat {
    /// Single-file archive with all resources (Chrome's "Save as MHTML").
    Mhtml,
    /// Current DOM serialised as HTML.
    Html,
    Pdf,
}

impl SaveFormat {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "mhtml" => Some(Self::Mhtml),
            "html" => Some(Self::Html),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }
}

/// Options for starting a browser.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    /// Browser executable; auto-detected when `None`.
    pub executable: Option<PathBuf>,
    /// Persistent profile directory (Chromium `--user-data-dir`).
    pub user_data_dir: Option<PathBuf>,
    pub site_isolation: bool,
    /// None preserves the original settings for temporary and legacy launches.
    pub storage: Option<weave_schema::profile::Storage>,
    pub headless: bool,
    /// `http://`, `https://` or `socks5://` proxy URL.
    pub proxy: Option<String>,
    pub user_agent: Option<String>,
    /// Screen and viewport size in CSS pixels.
    pub window_size: Option<(u32, u32)>,
    /// Device pixel ratio for the emulated screen (default 1).
    pub device_scale_factor: Option<f64>,
    /// BCP 47 locale, e.g. `en-US`, or `auto-from-proxy`; sets
    /// `navigator.language` and `Accept-Language`.
    pub locale: Option<String>,
    /// IANA time zone, e.g. `Europe/Kyiv`, or `auto-from-proxy`.
    pub timezone: Option<String>,
    /// Latitude and longitude for the geolocation API. Set automatically
    /// with `auto-from-proxy`.
    pub geolocation: Option<(f64, f64)>,
    /// Extra command-line switches.
    pub args: Vec<String>,
    /// Fingerprint values beyond the basics above.
    pub spoof: Spoof,
    /// Turn off the stealth patches (for debugging detection issues).
    pub no_stealth: bool,
    /// Instant mouse and keyboard instead of human-like movement and
    /// typing rhythm (faster; for tests and sites that don't watch input).
    pub no_human: bool,
    /// Present a Chromium or Chrome for Testing build as Google Chrome in
    /// client hints (set for pinned builds).
    pub as_chrome: bool,
}

/// Fingerprint values that make a browser look like a particular machine.
///
/// `LaunchOptions::user_agent` may contain `{chromeVersion}` and
/// `{chromeMajor}`; they are filled in with the real browser's version so the
/// user agent always matches the engine's features.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spoof {
    /// `navigator.platform`, e.g. `MacIntel`, `Win32`, `Linux x86_64`.
    pub platform: Option<String>,
    /// Client-hints platform: `macOS`, `Windows` or `Linux`.
    pub ua_platform: Option<String>,
    pub platform_version: Option<String>,
    /// Client-hints architecture: `arm` or `x86`.
    pub architecture: Option<String>,
    pub hardware_concurrency: Option<u32>,
    pub device_memory: Option<f64>,
    pub webgl_vendor: Option<String>,
    pub webgl_renderer: Option<String>,
    /// Seed for canvas and audio noise. `None` disables the noise.
    pub noise_seed: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum DriverError {
    #[error("browser launch failed: {0}")]
    Launch(String),
    #[error("element not found: {0}")]
    NotFound(Target),
    #[error("not supported: {0}")]
    Unsupported(String),
    #[error("browser protocol error: {0}")]
    Protocol(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, DriverError>;

/// Everything the engine can ask a browser to do.
///
/// One driver instance is one browser with one active tab, owned by one run.
#[allow(async_fn_in_trait)]
pub trait BrowserDriver {
    async fn navigate(&mut self, url: &str) -> Result<()>;
    async fn back(&mut self) -> Result<()>;
    async fn reload(&mut self) -> Result<()>;
    async fn current_url(&mut self) -> Result<String>;
    async fn click(&mut self, target: &Target) -> Result<()>;
    async fn type_text(&mut self, target: &Target, text: &str) -> Result<()>;
    async fn press_key(&mut self, key: &str) -> Result<()>;
    /// Visible text of the first matching element.
    async fn text(&mut self, target: &Target) -> Result<String>;
    /// Wait until the target exists or the timeout passes.
    async fn wait_for(&mut self, target: &Target, timeout_ms: u64) -> Result<()>;
    /// Run JavaScript in the page and return its JSON result.
    async fn evaluate(&mut self, script: &str) -> Result<Value>;
    async fn screenshot(&mut self, path: &Path, full_page: bool) -> Result<()>;
    async fn save_page(&mut self, format: SaveFormat, path: &Path) -> Result<()>;
    async fn close(self) -> Result<()>;

    // ---- tabs ------------------------------------------------------------

    /// Open a tab (optionally at `url`), make it active, return its index.
    async fn new_tab(&mut self, _url: Option<&str>) -> Result<usize> {
        Err(DriverError::Unsupported("tabs".into()))
    }
    /// Make tab `index` active. Tabs the page opened itself (popups,
    /// `target=_blank` links) are included, newest last.
    async fn switch_tab(&mut self, _index: usize) -> Result<()> {
        Err(DriverError::Unsupported("tabs".into()))
    }
    /// Close the active tab and activate the previous one.
    async fn close_tab(&mut self) -> Result<()> {
        Err(DriverError::Unsupported("tabs".into()))
    }

    // ---- more input --------------------------------------------------------

    /// How many elements each entry of the target's `any` list matches
    /// (-1 for an invalid selector). For selector testers.
    async fn count(&mut self, _target: &Target) -> Result<Vec<i64>> {
        Err(DriverError::Unsupported("count".into()))
    }
    /// Pick an option of a `<select>` by value, or by visible text.
    async fn select_option(&mut self, _target: &Target, _value: &str) -> Result<()> {
        Err(DriverError::Unsupported("selectOption".into()))
    }
    /// Press the mouse on `from`, move to `to`, release. Uses HTML5
    /// drag-and-drop events when the source is `draggable`.
    async fn drag(&mut self, _from: &Target, _to: DragTo) -> Result<()> {
        Err(DriverError::Unsupported("drag".into()))
    }
    /// Turn human-like input on or off from now on (a step can override the
    /// launch setting). Returns the previous setting.
    fn set_human_input(&mut self, _on: bool) -> bool {
        false
    }

    /// A small JPEG of what the tab shows, at most `max_width` pixels wide,
    /// for live previews.
    async fn thumbnail(&mut self, _max_width: u32) -> Result<Vec<u8>> {
        Err(DriverError::Unsupported("thumbnail".into()))
    }

    async fn set_viewport(&mut self, _width: u32, _height: u32) -> Result<()> {
        Err(DriverError::Unsupported("setViewport".into()))
    }
    async fn hover(&mut self, _target: &Target) -> Result<()> {
        Err(DriverError::Unsupported("hover".into()))
    }
    /// Scroll an element into view, or the page by `dx`, `dy` pixels.
    async fn scroll(&mut self, _target: Option<&Target>, _dx: i64, _dy: i64) -> Result<()> {
        Err(DriverError::Unsupported("scroll".into()))
    }
    /// PNG of one element (e.g. an image captcha).
    async fn element_screenshot(&mut self, _target: &Target) -> Result<Vec<u8>> {
        Err(DriverError::Unsupported("element screenshot".into()))
    }
    /// Put files into an `<input type=file>`.
    async fn upload_files(&mut self, _target: &Target, _paths: &[PathBuf]) -> Result<()> {
        Err(DriverError::Unsupported("uploadFile".into()))
    }
    /// Click `target`, wait for the download it starts, save it at `path`.
    /// Returns the file name the site suggested.
    async fn download_by_click(
        &mut self,
        _target: &Target,
        _path: &Path,
        _timeout_ms: u64,
    ) -> Result<String> {
        Err(DriverError::Unsupported("download by click".into()))
    }

    // ---- what HTTP steps need to look like this browser ------------------

    /// `Cookie` header value the browser would send to `url`.
    async fn cookie_header(&mut self, _url: &str) -> Result<String> {
        Ok(String::new())
    }
    /// The user agent pages see.
    async fn user_agent(&mut self) -> Result<String> {
        Ok(String::new())
    }
    /// Proxy URL including credentials, if any.
    fn proxy(&self) -> Option<String> {
        None
    }

    // ---- cookies and site data ---------------------------------------------

    /// Every cookie in the browser, as DevTools `Network.Cookie` objects.
    async fn all_cookies(&mut self) -> Result<Vec<Value>> {
        Err(DriverError::Unsupported("cookies".into()))
    }
    /// Add or replace cookies given as DevTools `Network.CookieParam` objects.
    async fn set_cookies(&mut self, _cookies: Vec<Value>) -> Result<()> {
        Err(DriverError::Unsupported("cookies".into()))
    }
    /// Delete these cookies (objects with `name`, `domain` and `path`).
    async fn delete_cookies(&mut self, _cookies: &[Value]) -> Result<()> {
        Err(DriverError::Unsupported("cookies".into()))
    }
    /// Clear storage of one origin; `types` is a comma list of DevTools
    /// storage types or `all`.
    async fn clear_site_data(&mut self, _origin: &str, _types: &str) -> Result<()> {
        Err(DriverError::Unsupported("clearStorage".into()))
    }
}

/// Create parent directories, then write bytes.
pub(crate) async fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        weave_schema::private_fs::create_dir_all(dir)?;
    }
    use tokio::io::AsyncWriteExt;
    let mut file = tokio::fs::File::from_std(weave_schema::private_fs::create(path)?);
    file.write_all(bytes).await?;
    file.flush().await?;
    Ok(())
}
