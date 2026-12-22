use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chromey::auth::Credentials;
use chromey::cdp::browser_protocol::browser::{
    SetDownloadBehaviorBehavior, SetDownloadBehaviorParams,
};
use chromey::cdp::browser_protocol::dom::SetFileInputFilesParams;
use chromey::cdp::browser_protocol::emulation::{
    SetDeviceMetricsOverrideParams, SetGeolocationOverrideParams,
    SetHardwareConcurrencyOverrideParams, SetLocaleOverrideParams, SetTimezoneOverrideParams,
    SetUserAgentOverrideParams, UserAgentBrandVersion, UserAgentMetadata,
};
use chromey::cdp::browser_protocol::network::GetCookiesParams;
use chromey::cdp::browser_protocol::page::{
    AddScriptToEvaluateOnNewDocumentParams, CaptureSnapshotFormat, CaptureSnapshotParams,
    PrintToPdfParams, RemoveScriptToEvaluateOnNewDocumentParams, ScriptIdentifier,
};
use chromey::cdp::js_protocol::runtime::{
    AddBindingParams, DisableParams as RuntimeDisable, EnableParams as RuntimeEnable,
    EventBindingCalled, RemoveBindingParams,
};
use chromey::page::{Page, ScreenshotParams};
use chromey::{Browser, BrowserConfig};
use futures::StreamExt;
use serde_json::Value;
use tokio::task::JoinHandle;

use crate::human::{Hand, Pt, Rng};
use crate::{
    BrowserDriver, DragTo, DriverError, LaunchOptions, Result, SaveFormat, Spoof, Target,
    write_file,
};

mod input;

const STEALTH_JS: &str = include_str!("stealth.js");
const RECORDER_JS: &str = include_str!("recorder.js");
const TARGETGEN_JS: &str = include_str!("targetgen.js");
const PICKER_JS: &str = include_str!("picker.js");
const RECORD_BINDING: &str = "__weaveRecord";

/// Chromium switches. Puppeteer's defaults without `--enable-automation`
/// (which shows the "controlled by automated software" bar and is a bot tell)
/// and without a fixed `--lang`.
const BASE_ARGS: &[&str] = &[
    "--disable-background-networking",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-breakpad",
    "--disable-client-side-phishing-detection",
    "--disable-component-extensions-with-background-pages",
    "--disable-default-apps",
    "--disable-dev-shm-usage",
    "--disable-extensions",
    "--disable-features=TranslateUI",
    "--disable-hang-monitor",
    "--disable-ipc-flooding-protection",
    "--disable-popup-blocking",
    "--disable-prompt-on-repost",
    "--disable-renderer-backgrounding",
    "--disable-sync",
    "--force-color-profile=srgb",
    "--metrics-recording-only",
    "--no-first-run",
    "--disable-blink-features=AutomationControlled",
];

fn launch_args(opts: &LaunchOptions) -> Vec<String> {
    use weave_schema::profile::{Keyring, Storage, StorageMode};
    let mut base = BASE_ARGS.to_vec();
    if !opts.site_isolation {
        base.extend([
            "--disable-features=IsolateOrigins,site-per-process",
            "--disable-site-isolation-trials",
        ]);
    }
    match &opts.storage {
        None
        | Some(Storage {
            mode: StorageMode::Shareable,
            ..
        }) => {
            base.extend(["--password-store=basic", "--use-mock-keychain"]);
        }
        Some(storage) => {
            if let Some(keyring) = storage.keyring {
                base.push(match keyring {
                    Keyring::Libsecret => "--password-store=gnome-libsecret",
                    Keyring::Kwallet5 => "--password-store=kwallet5",
                    Keyring::Kwallet6 => "--password-store=kwallet6",
                });
            }
        }
    }
    merge_feature_args(&base, &opts.args)
}

fn proto(e: impl std::fmt::Display) -> DriverError {
    DriverError::Protocol(e.to_string())
}

/// Chrome or Chromium driven over the DevTools Protocol.
pub struct ChromeDriver {
    browser: Browser,
    /// The active tab; steps act on it.
    page: Page,
    /// Tabs opened by Weave or adopted from popups, in opening order.
    pages: Vec<Page>,
    handler: JoinHandle<()>,
    opts: LaunchOptions,
    real: RealBrowser,
    credentials: Option<(String, String)>,
    /// Folder where clicked downloads land before being moved.
    downloads: Option<tempfile::TempDir>,
    /// Throwaway data dir for runs without a profile; deleted on close.
    _temp_profile: Option<tempfile::TempDir>,
    recording: Option<Recording>,
    /// Human-like mouse and typing (see [`crate::human`]).
    human: bool,
    hand: Hand,
    rng: Rng,
    /// Where the mouse is, viewport CSS pixels.
    mouse: Pt,
}

/// An active recorder: user actions arrive through a CDP binding.
struct Recording {
    actions: Arc<Mutex<Vec<Value>>>,
    script: ScriptIdentifier,
    listener: JoinHandle<()>,
}

/// Chrome in its usual install folders, for installs the browser library's
/// own search misses (on Windows it only reads the registry). `None` leaves
/// the search to that library.
fn installed_chrome() -> Option<std::path::PathBuf> {
    // `CHROME=<path>` still wins, as with the library's own search.
    if !cfg!(windows) || std::env::var_os("CHROME").is_some() {
        return None;
    }
    const REL: &str = r"Google\Chrome\Application\chrome.exe";
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|dir| std::path::PathBuf::from(dir).join(REL))
        .find(|p| p.is_file())
}

impl ChromeDriver {
    /// Keep cookie contents inside the browser adapter. Never broaden an
    /// exact deletion to a shared or partitioned cookie.
    pub async fn clear_matching_cookies(&self, selected: impl Fn(&str) -> bool) -> Result<bool> {
        use chromey::cdp::browser_protocol::{
            network::DeleteCookiesParams, storage::GetCookiesParams,
        };
        let cookies = self
            .browser
            .execute(GetCookiesParams::default())
            .await
            .map_err(proto)?
            .result
            .cookies;
        let mut complete = true;
        for cookie in cookies {
            if !selected(&cookie.domain) {
                continue;
            }
            if cookie.partition_key.is_some() || cookie.partition_key_opaque == Some(true) {
                complete = false;
                continue;
            }
            let mut delete = DeleteCookiesParams::new(cookie.name);
            delete.domain = Some(cookie.domain);
            delete.path = Some(cookie.path);
            self.page.execute(delete).await.map_err(proto)?;
        }
        Ok(complete)
    }

    /// Has the user quit the browser or closed its last window?
    pub async fn windows_closed(&mut self) -> bool {
        self.handler.is_finished()
            || self
                .browser
                .pages()
                .await
                .is_ok_and(|pages| pages.is_empty())
    }

    pub async fn launch(mut opts: LaunchOptions) -> Result<Self> {
        let auto_tz = opts.timezone.as_deref() == Some(crate::geo::AUTO);
        let auto_locale = opts.locale.as_deref() == Some(crate::geo::AUTO);
        if auto_tz || auto_locale {
            let geo = crate::geo::lookup(opts.proxy.as_deref()).await?;
            tracing::info!(ip = %geo.ip, country = %geo.country, tz = %geo.timezone, "proxy location");
            if auto_tz {
                opts.timezone = Some(geo.timezone.clone());
                opts.geolocation.get_or_insert((geo.lat, geo.lon));
            }
            if auto_locale {
                opts.locale = Some(crate::geo::locale_for(&geo.country).to_owned());
            }
        }
        let mut b = BrowserConfig::builder()
            .disable_default_args()
            .args(launch_args(&opts));
        if !opts.headless {
            b = b.with_head();
        }
        if let Some(exe) = opts.executable.clone().or_else(installed_chrome) {
            b = b.chrome_executable(exe);
        }
        // Every browser needs its own data dir, or parallel launches collide
        // on Chromium's profile lock.
        let temp_profile = match &opts.user_data_dir {
            Some(dir) => {
                weave_schema::private_fs::create_dir_all(dir)?;
                b = b.user_data_dir(dir);
                None
            }
            None => {
                let dir = tempfile::Builder::new()
                    .prefix("weave-browser-")
                    .tempdir()?;
                b = b.user_data_dir(dir.path());
                Some(dir)
            }
        };
        if let Some((w, h)) = opts.window_size {
            b = b.window_size(w, h);
        }
        let proxy = opts.proxy.as_deref().map(split_proxy_auth);
        if let Some((server, _)) = &proxy {
            b = b.arg(format!("--proxy-server={server}"));
        }
        if let Some(locale) = &opts.locale {
            b = b.arg(format!("--lang={locale}"));
        }
        if let Some(ua) = &opts.user_agent {
            b = b.arg(format!("--user-agent={ua}"));
        }
        // Containers usually run as root without a user namespace.
        if std::env::var_os("WEAVE_NO_SANDBOX").is_some() {
            b = b.no_sandbox();
        }
        let config = b.build().map_err(DriverError::Launch)?;

        let (browser, mut events) = Browser::launch(config)
            .await
            .map_err(|e| DriverError::Launch(e.to_string()))?;
        let handler = tokio::spawn(async move {
            while let Some(event) = events.next().await {
                if let Err(e) = event {
                    tracing::debug!("browser handler: {e}");
                }
            }
        });
        let page = browser.new_page("about:blank").await.map_err(proto)?;
        let credentials = proxy.and_then(|(_, auth)| auth);
        if let Some((username, password)) = credentials.clone() {
            page.authenticate(Credentials { username, password })
                .await
                .map_err(proto)?;
        }
        let real = RealBrowser::probe(&browser, &page, opts.as_chrome).await?;
        let seed = opts
            .spoof
            .noise_seed
            .unwrap_or_else(|| Rng::from_clock().next_u64());
        let mut rng = Rng::from_clock();
        let (vw, vh) = opts.window_size.unwrap_or((1280, 800));
        let mouse = (
            rng.range(0.3, 0.7) * vw as f64,
            rng.range(0.3, 0.7) * vh as f64,
        );
        let driver = Self {
            human: !opts.no_human,
            hand: Hand::from_seed(seed),
            rng,
            mouse,
            browser,
            pages: vec![page.clone()],
            page,
            handler,
            _temp_profile: temp_profile,
            recording: None,
            opts,
            real,
            credentials,
            downloads: None,
        };
        let page = driver.page.clone();
        driver.prepare(&page, false).await?;
        Ok(driver)
    }

    /// Apply the fingerprint and stealth patches to a tab. Every tab needs
    /// them; overrides are per tab in Chrome.
    async fn prepare(&self, page: &Page, auth: bool) -> Result<()> {
        let opts = &self.opts;
        let real = &self.real;
        if auth && let Some((username, password)) = self.credentials.clone() {
            page.authenticate(Credentials { username, password })
                .await
                .map_err(proto)?;
        }
        let ua = match &opts.user_agent {
            Some(ua) => ua
                .replace("{chromeVersion}", &real.full_version)
                .replace("{chromeMajor}", &real.major),
            // Headless Chrome announces itself as "HeadlessChrome".
            None => real.user_agent.replace("HeadlessChrome", "Chrome"),
        };
        let mut ua_params = SetUserAgentOverrideParams::new(ua);
        ua_params.accept_language = opts.locale.as_deref().map(accept_language);
        ua_params.platform = opts.spoof.platform.clone();
        ua_params.user_agent_metadata = Some(real.metadata(&opts.spoof));
        page.execute(ua_params).await.map_err(proto)?;
        if let Some(n) = opts.spoof.hardware_concurrency {
            page.execute(SetHardwareConcurrencyOverrideParams::new(n as i64))
                .await
                .map_err(proto)?;
        }
        if !opts.no_stealth {
            let script = STEALTH_JS.replace("__WEAVE_CFG__", &stealth_config(opts).to_string());
            page.add_script_to_evaluate_on_new_document(Some(script))
                .await
                .map_err(proto)?;
        }
        if let Some((w, h)) = opts.window_size {
            Self::metrics(page, opts, w, h).await?;
        }
        if let Some(tz) = &opts.timezone {
            page.emulate_timezone(SetTimezoneOverrideParams::new(tz.clone()))
                .await
                .map_err(proto)?;
        }
        if let Some(locale) = &opts.locale {
            let params = SetLocaleOverrideParams {
                locale: Some(locale.clone()),
            };
            page.emulate_locale(params).await.map_err(proto)?;
        }
        if let Some((lat, lon)) = opts.geolocation {
            let g = SetGeolocationOverrideParams {
                latitude: Some(lat),
                longitude: Some(lon),
                accuracy: Some(50.0),
                ..Default::default()
            };
            page.execute(g).await.map_err(proto)?;
        }
        Ok(())
    }

    /// Viewport `w`x`h`; the screen stays the profile's screen.
    async fn metrics(page: &Page, opts: &LaunchOptions, w: u32, h: u32) -> Result<()> {
        let dpr = opts.device_scale_factor.unwrap_or(1.0);
        let (sw, sh) = opts.window_size.unwrap_or((w, h));
        let mut m = SetDeviceMetricsOverrideParams::new(w, h, dpr, false);
        m.screen_width = Some(sw.into());
        m.screen_height = Some(sh.into());
        page.execute(m).await.map_err(proto)?;
        Ok(())
    }

    /// Start reporting what the user does in the page (clicks, typing,
    /// key presses, page loads). Read the actions with
    /// [`recorded`](Self::recorded).
    pub async fn start_recording(&mut self) -> Result<()> {
        if self.recording.is_some() {
            return Ok(());
        }
        let actions = Arc::new(Mutex::new(Vec::new()));
        let mut events = self
            .page
            .event_listener::<EventBindingCalled>()
            .await
            .map_err(proto)?;
        let sink = actions.clone();
        let listener = tokio::spawn(async move {
            while let Some(ev) = events.next().await {
                if ev.name != RECORD_BINDING {
                    continue;
                }
                if let Ok(v) = serde_json::from_str::<Value>(&ev.payload) {
                    sink.lock().unwrap().push(v);
                }
            }
        });
        self.page
            .execute(AddBindingParams::new(RECORD_BINDING))
            .await
            .map_err(proto)?;
        // Bindings only reach new documents while the Runtime domain is on.
        // Sites can notice that, so it stays on only while recording.
        self.page
            .execute(RuntimeEnable::default())
            .await
            .map_err(proto)?;
        let script = self
            .page
            .execute(AddScriptToEvaluateOnNewDocumentParams::new(recorder_js()))
            .await
            .map_err(proto)?
            .result
            .identifier
            .clone();
        // The current document already loaded; hook it too.
        let _ = self.page.evaluate(recorder_js()).await;
        self.recording = Some(Recording {
            actions,
            script,
            listener,
        });
        Ok(())
    }

    /// Actions recorded so far, oldest first, as reported by `recorder.js`:
    /// `{kind: load|click|type|press|select, target?, text?, key?, value?, url?, at}`.
    pub fn recorded(&self) -> Vec<Value> {
        self.recording
            .as_ref()
            .map(|r| r.actions.lock().unwrap().clone())
            .unwrap_or_default()
    }

    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Show the element picker in the active tab: the next element the
    /// user clicks becomes a target. Read it with [`picked`](Self::picked).
    pub async fn start_picker(&mut self) -> Result<()> {
        let js = PICKER_JS.replace("__WEAVE_FIND__", input::find_fn());
        let _ = self
            .evaluate("window.__weavePicked = undefined, delete window.__weavePicked")
            .await;
        self.evaluate(&js).await?;
        self.page.bring_to_front().await.map_err(proto)?;
        Ok(())
    }

    /// What the picker got: `None` while it waits, `Some(Value::Null)` if
    /// the user pressed Escape, else the target in scenario-file form.
    pub async fn picked(&mut self) -> Result<Option<Value>> {
        let v = self
            .evaluate(
                "(() => { const v = window.__weavePicked; \
                 if (v !== undefined) delete window.__weavePicked; return v === undefined ? null : v; })()",
            )
            .await?;
        Ok(match v.as_str() {
            None => None,
            Some("cancel") => Some(Value::Null),
            Some(json) => Some(serde_json::from_str(json).map_err(proto)?),
        })
    }

    /// Stop the picker without a result.
    pub async fn stop_picker(&mut self) -> Result<()> {
        self.evaluate("window.__weavePickerStop && window.__weavePickerStop()")
            .await?;
        Ok(())
    }

    /// Count what each entry of the target matches and outline the matches
    /// in the page for a moment.
    pub async fn test_target(&mut self, target: &Target) -> Result<Vec<i64>> {
        self.count_matches(target, true).await
    }

    /// Stop recording and return everything recorded.
    pub async fn stop_recording(&mut self) -> Result<Vec<Value>> {
        let Some(rec) = self.recording.take() else {
            return Ok(Vec::new());
        };
        let _ = self
            .page
            .execute(RemoveScriptToEvaluateOnNewDocumentParams::new(rec.script))
            .await;
        let _ = self
            .page
            .execute(RemoveBindingParams::new(RECORD_BINDING))
            .await;
        let _ = self.page.execute(RuntimeDisable::default()).await;
        rec.listener.abort();
        let actions = rec.actions.lock().unwrap().clone();
        Ok(actions)
    }
}

impl BrowserDriver for ChromeDriver {
    async fn navigate(&mut self, url: &str) -> Result<()> {
        self.page.goto(url).await.map_err(proto)?;
        Ok(())
    }

    async fn back(&mut self) -> Result<()> {
        self.evaluate("history.back()").await?;
        self.page.wait_for_navigation().await.map_err(proto)?;
        Ok(())
    }

    async fn reload(&mut self) -> Result<()> {
        self.page.reload().await.map_err(proto)?;
        Ok(())
    }

    async fn current_url(&mut self) -> Result<String> {
        Ok(self.page.url().await.map_err(proto)?.unwrap_or_default())
    }

    async fn click(&mut self, target: &Target) -> Result<()> {
        let el = self.find(target).await?;
        self.click_el(&el).await
    }

    async fn type_text(&mut self, target: &Target, text: &str) -> Result<()> {
        let el = self.find(target).await?;
        self.type_into(&el, text).await
    }

    async fn press_key(&mut self, key: &str) -> Result<()> {
        self.page.press_key(key).await.map_err(proto)?;
        Ok(())
    }

    async fn text(&mut self, target: &Target) -> Result<String> {
        let el = self.find(target).await?;
        // Form fields: their current value, which is what people read.
        let v = self
            .call_on(
                &el,
                "function () { return /^(INPUT|TEXTAREA|SELECT)$/.test(this.tagName) ? this.value : (this.innerText ?? this.textContent ?? ''); }",
                vec![],
            )
            .await?;
        Ok(v.as_str().unwrap_or_default().to_owned())
    }

    async fn wait_for(&mut self, target: &Target, timeout_ms: u64) -> Result<()> {
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            match self.resolve(target).await {
                Ok(Some(_)) => return Ok(()),
                // A frame that isn't there yet counts as not found yet.
                Ok(None) | Err(DriverError::NotFound(_)) => {}
                Err(e) => return Err(e),
            }
            if Instant::now() >= deadline {
                return Err(DriverError::NotFound(target.clone()));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn evaluate(&mut self, script: &str) -> Result<Value> {
        let res = self.page.evaluate(script).await.map_err(|e| match e {
            // A script error: report the thrown message, not the CDP dump.
            chromey::error::CdpError::JavascriptException(d) => {
                let text = d
                    .exception
                    .as_ref()
                    .and_then(|x| x.description.clone())
                    .and_then(|desc| desc.lines().next().map(str::to_owned))
                    .unwrap_or_else(|| d.text.clone());
                DriverError::Protocol(format!("script error: {text}"))
            }
            other => proto(other),
        })?;
        Ok(res.value().cloned().unwrap_or(Value::Null))
    }

    async fn screenshot(&mut self, path: &Path, full_page: bool) -> Result<()> {
        let params = ScreenshotParams::builder().full_page(full_page).build();
        let png = self.page.screenshot(params).await.map_err(proto)?;
        write_file(path, &png).await
    }

    async fn save_page(&mut self, format: SaveFormat, path: &Path) -> Result<()> {
        let bytes = match format {
            SaveFormat::Mhtml => {
                let params = CaptureSnapshotParams {
                    format: Some(CaptureSnapshotFormat::Mhtml),
                };
                let res = self.page.execute(params).await.map_err(proto)?;
                res.result.data.clone().into_bytes()
            }
            SaveFormat::Html => self.page.content().await.map_err(proto)?.into_bytes(),
            SaveFormat::Pdf => self
                .page
                .pdf(PrintToPdfParams::default())
                .await
                .map_err(proto)?,
        };
        write_file(path, &bytes).await
    }

    async fn new_tab(&mut self, url: Option<&str>) -> Result<usize> {
        // Patch the tab while it is blank, so the first page already sees them.
        let page = self.browser.new_page("about:blank").await.map_err(proto)?;
        self.prepare(&page, true).await?;
        self.pages.push(page.clone());
        self.page = page;
        if let Some(url) = url {
            self.page.goto(url).await.map_err(proto)?;
        }
        Ok(self.pages.len() - 1)
    }

    async fn switch_tab(&mut self, index: usize) -> Result<()> {
        // Adopt tabs the page opened by itself.
        let known: Vec<_> = self.pages.iter().map(|p| p.target_id().clone()).collect();
        for page in self.browser.pages().await.map_err(proto)? {
            if !known.contains(page.target_id()) {
                // Its first document loaded unpatched; later ones are patched.
                self.prepare(&page, true).await?;
                self.pages.push(page);
            }
        }
        let page = self.pages.get(index).cloned().ok_or_else(|| {
            DriverError::Unsupported(format!(
                "no tab {index}; {} open (first is 0)",
                self.pages.len()
            ))
        })?;
        page.bring_to_front().await.map_err(proto)?;
        self.page = page;
        Ok(())
    }

    async fn close_tab(&mut self) -> Result<()> {
        if self.pages.len() <= 1 {
            return Err(DriverError::Unsupported("cannot close the last tab".into()));
        }
        let id = self.page.target_id().clone();
        self.pages.retain(|p| p.target_id() != &id);
        let closing = std::mem::replace(
            &mut self.page,
            self.pages.last().cloned().expect("one tab left"),
        );
        closing.close().await.map_err(proto)?;
        self.page.bring_to_front().await.map_err(proto)?;
        Ok(())
    }

    async fn set_viewport(&mut self, width: u32, height: u32) -> Result<()> {
        Self::metrics(&self.page, &self.opts, width, height).await
    }

    async fn hover(&mut self, target: &Target) -> Result<()> {
        let el = self.find(target).await?;
        self.hover_el(&el).await
    }

    async fn scroll(&mut self, target: Option<&Target>, dx: i64, dy: i64) -> Result<()> {
        match target {
            Some(t) => {
                let el = self.find(t).await?;
                self.scroll_to(&el).await?;
            }
            None if self.human => self.wheel(dx, dy).await?,
            None => {
                self.evaluate(&format!("window.scrollBy({dx}, {dy})"))
                    .await?;
            }
        }
        Ok(())
    }

    async fn element_screenshot(&mut self, target: &Target) -> Result<Vec<u8>> {
        use chromey::cdp::browser_protocol::page::{
            CaptureScreenshotFormat, CaptureScreenshotParams, GetLayoutMetricsParams, Viewport,
        };
        let el = self.find(target).await?;
        self.scroll_to(&el).await?;
        let r = self.rect(&el).await?;
        // The clip is in page coordinates; the box is in viewport ones.
        let m = self
            .page
            .execute(GetLayoutMetricsParams::default())
            .await
            .map_err(proto)?;
        let vv = &m.result.css_visual_viewport;
        let shot = self
            .page
            .execute(CaptureScreenshotParams {
                format: Some(CaptureScreenshotFormat::Png),
                clip: Some(Viewport {
                    x: r.x + vv.page_x,
                    y: r.y + vv.page_y,
                    width: r.w.max(1.0),
                    height: r.h.max(1.0),
                    scale: 1.0,
                }),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(&shot.result.data.0)
            .map_err(proto)
    }

    async fn thumbnail(&mut self, max_width: u32) -> Result<Vec<u8>> {
        use chromey::cdp::browser_protocol::page::{
            CaptureScreenshotFormat, CaptureScreenshotParams, GetLayoutMetricsParams, Viewport,
        };
        let m = self
            .page
            .execute(GetLayoutMetricsParams::default())
            .await
            .map_err(proto)?;
        let vv = &m.result.css_visual_viewport;
        let scale = (max_width as f64 / vv.client_width.max(1.0)).min(1.0);
        let shot = self
            .page
            .execute(CaptureScreenshotParams {
                format: Some(CaptureScreenshotFormat::Jpeg),
                quality: Some(55),
                clip: Some(Viewport {
                    x: vv.page_x,
                    y: vv.page_y,
                    width: vv.client_width.max(1.0),
                    height: vv.client_height.max(1.0),
                    scale,
                }),
                ..Default::default()
            })
            .await
            .map_err(proto)?;
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(&shot.result.data.0)
            .map_err(proto)
    }

    async fn count(&mut self, target: &Target) -> Result<Vec<i64>> {
        self.count_matches(target, false).await
    }

    async fn select_option(&mut self, target: &Target, value: &str) -> Result<()> {
        let el = self.find(target).await?;
        self.select_el(&el, value).await
    }

    async fn drag(&mut self, from: &Target, to: DragTo) -> Result<()> {
        self.drag_el(from, to).await
    }

    fn set_human_input(&mut self, on: bool) -> bool {
        std::mem::replace(&mut self.human, on)
    }

    async fn upload_files(&mut self, target: &Target, paths: &[PathBuf]) -> Result<()> {
        let el = self.find(target).await?;
        let mut files = Vec::new();
        for p in paths {
            if !p.is_file() {
                return Err(DriverError::Unsupported(format!(
                    "no file at {}",
                    p.display()
                )));
            }
            files.push(std::path::absolute(p)?.to_string_lossy().into_owned());
        }
        let mut params = SetFileInputFilesParams::new(files);
        params.backend_node_id = Some(el.backend);
        self.page.execute(params).await.map_err(proto)?;
        Ok(())
    }

    async fn download_by_click(
        &mut self,
        target: &Target,
        path: &Path,
        timeout_ms: u64,
    ) -> Result<String> {
        if self.downloads.is_none() {
            let dir = tempfile::Builder::new().prefix("weave-dl-").tempdir()?;
            let mut p = SetDownloadBehaviorParams::new(SetDownloadBehaviorBehavior::AllowAndName);
            p.download_path = Some(dir.path().to_string_lossy().into_owned());
            p.events_enabled = Some(true);
            self.browser.execute(p).await.map_err(proto)?;
            self.downloads = Some(dir);
        }
        let dir = self
            .downloads
            .as_ref()
            .expect("set above")
            .path()
            .to_owned();
        // Chromey does not deliver the browser's download events, so watch
        // the folder: Chrome names each file by a fresh GUID and keeps a
        // `.crdownload` file next to it until the download finishes.
        let before = list_dir(&dir).await?;
        let el = self.find(target).await?;
        let attr = |v: Value| v.as_str().map(str::to_owned);
        let download = attr(
            self.call_on(
                &el,
                "function () { return this.getAttribute('download'); }",
                vec![],
            )
            .await?,
        );
        let href = attr(
            self.call_on(
                &el,
                "function () { return this.getAttribute('href'); }",
                vec![],
            )
            .await?,
        );
        let suggested = match download {
            Some(name) if !name.is_empty() => name,
            _ => href
                .and_then(|h| {
                    h.rsplit('/')
                        .next()
                        .map(|s| s.split('?').next().unwrap_or(s).to_owned())
                })
                .unwrap_or_default(),
        };
        self.click_el(&el).await?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let mut last_size = None;
        let guid = loop {
            if Instant::now() >= deadline {
                return Err(proto(format!(
                    "no finished download within {timeout_ms} ms"
                )));
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
            let now = list_dir(&dir).await?;
            let partial = now.iter().any(|n| n.ends_with(".crdownload"));
            let Some(new) = now
                .iter()
                .find(|n| !before.contains(n) && !n.ends_with(".crdownload"))
            else {
                continue;
            };
            if partial {
                continue;
            }
            // Wait until the size stops changing, to be safe.
            let size = tokio::fs::metadata(dir.join(new)).await?.len();
            if last_size == Some(size) {
                break new.clone();
            }
            last_size = Some(size);
        };
        let name = suggested;
        if let Some(parent) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            weave_schema::private_fs::create_dir_all(parent)?;
        }
        // Chromium chose the temporary file's permissions. Stream into a
        // private destination instead of inheriting that mode on rename.
        let from = dir.join(&guid);
        let mut source = tokio::fs::File::open(&from).await?;
        let mut dest = tokio::fs::File::from_std(weave_schema::private_fs::create(path)?);
        tokio::io::copy(&mut source, &mut dest).await?;
        drop(source);
        let _ = tokio::fs::remove_file(&from).await;
        Ok(name)
    }

    async fn cookie_header(&mut self, url: &str) -> Result<String> {
        let params = GetCookiesParams {
            urls: Some(vec![url.to_owned()]),
        };
        let res = self.page.execute(params).await.map_err(proto)?;
        Ok(res
            .result
            .cookies
            .iter()
            .map(|c| format!("{}={}", c.name, c.value))
            .collect::<Vec<_>>()
            .join("; "))
    }

    async fn user_agent(&mut self) -> Result<String> {
        let v = self.evaluate("navigator.userAgent").await?;
        Ok(v.as_str().unwrap_or_default().to_owned())
    }

    fn proxy(&self) -> Option<String> {
        self.opts.proxy.clone()
    }

    async fn all_cookies(&mut self) -> Result<Vec<Value>> {
        use chromey::cdp::browser_protocol::storage::GetCookiesParams as AllCookies;
        let res = self
            .browser
            .execute(AllCookies::default())
            .await
            .map_err(proto)?;
        res.result
            .cookies
            .iter()
            .map(|c| serde_json::to_value(c).map_err(proto))
            .collect()
    }

    async fn set_cookies(&mut self, cookies: Vec<Value>) -> Result<()> {
        use chromey::cdp::browser_protocol::network::CookieParam;
        use chromey::cdp::browser_protocol::storage::SetCookiesParams;
        let cookies = cookies
            .into_iter()
            .map(|c| {
                serde_json::from_value::<CookieParam>(c.clone())
                    .map_err(|e| DriverError::Protocol(format!("bad cookie {c}: {e}")))
            })
            .collect::<Result<Vec<_>>>()?;
        self.browser
            .execute(SetCookiesParams::new(cookies))
            .await
            .map_err(proto)?;
        Ok(())
    }

    async fn delete_cookies(&mut self, cookies: &[Value]) -> Result<()> {
        use chromey::cdp::browser_protocol::network::DeleteCookiesParams;
        for c in cookies {
            let mut p = DeleteCookiesParams::new(c["name"].as_str().unwrap_or_default());
            p.domain = c["domain"].as_str().map(str::to_owned);
            p.path = c["path"].as_str().map(str::to_owned);
            self.page.execute(p).await.map_err(proto)?;
        }
        Ok(())
    }

    async fn clear_site_data(&mut self, origin: &str, types: &str) -> Result<()> {
        use chromey::cdp::browser_protocol::storage::ClearDataForOriginParams;
        self.page
            .execute(ClearDataForOriginParams::new(origin, types))
            .await
            .map_err(proto)?;
        Ok(())
    }

    async fn close(mut self) -> Result<()> {
        if let Some(rec) = self.recording.take() {
            rec.listener.abort();
        }
        let _ = self.browser.close().await;
        let _ = self.browser.wait().await;
        self.handler.abort();
        Ok(())
    }
}

async fn list_dir(dir: &Path) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut rd = tokio::fs::read_dir(dir).await?;
    while let Some(e) = rd.next_entry().await? {
        out.push(e.file_name().to_string_lossy().into_owned());
    }
    Ok(out)
}

/// What the browser really is, read before any overrides.
struct RealBrowser {
    user_agent: String,
    full_version: String,
    major: String,
    brands: Vec<(String, String)>,
    platform: String,
    platform_version: String,
    architecture: String,
    bitness: String,
}

impl RealBrowser {
    async fn probe(browser: &Browser, page: &Page, as_chrome: bool) -> Result<Self> {
        let v = browser.version().await.map_err(proto)?;
        let full_version = v
            .product
            .split_once('/')
            .map(|(_, v)| v.to_owned())
            .unwrap_or_default();
        let major = full_version.split('.').next().unwrap_or("").to_owned();
        // Client hints only exist in secure contexts; chrome:// pages are
        // one and need no network.
        let script = "navigator.userAgentData ? navigator.userAgentData.getHighEntropyValues(\
                      ['platform','platformVersion','architecture','bitness']).then(h => \
                      ({...h, brands: navigator.userAgentData.brands})) : {}";
        let hints = match page.goto("chrome://version").await {
            Ok(_) => page.evaluate(script).await.ok(),
            Err(_) => None,
        };
        let _ = page.goto("about:blank").await;
        let hints = hints
            .and_then(|h| h.value().cloned())
            .unwrap_or(Value::Null);
        let field = |k: &str| hints[k].as_str().unwrap_or_default().to_owned();
        let mut brands = hints["brands"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|b| {
                        let brand = b["brand"].as_str().unwrap_or_default();
                        let brand = match brand {
                            "HeadlessChrome" | "Google Chrome for Testing" => "Google Chrome",
                            other => other,
                        };
                        (
                            brand.to_owned(),
                            b["version"].as_str().unwrap_or_default().to_owned(),
                        )
                    })
                    .collect()
            })
            .filter(|b: &Vec<_>| !b.is_empty())
            .unwrap_or_else(|| {
                vec![
                    ("Chromium".to_owned(), major.clone()),
                    ("Not.A/Brand".to_owned(), "24".to_owned()),
                ]
            });
        // Plain Chromium builds only say "Chromium"; real Chrome users also
        // send "Google Chrome".
        if as_chrome && !brands.iter().any(|b| b.0 == "Google Chrome") {
            brands.insert(0, ("Google Chrome".to_owned(), major.clone()));
        }
        Ok(Self {
            user_agent: v.user_agent,
            full_version,
            major,
            brands,
            platform: field("platform"),
            platform_version: field("platformVersion"),
            architecture: field("architecture"),
            bitness: field("bitness"),
        })
    }

    /// Client hints (`navigator.userAgentData`, `Sec-CH-UA-*`) that agree
    /// with the spoofed platform and the real engine version.
    fn metadata(&self, spoof: &Spoof) -> UserAgentMetadata {
        let brand = |b: &(String, String), full: bool| {
            let is_grease = !b.0.contains("Chrom");
            let version = match (full, is_grease) {
                (true, false) => self.full_version.clone(),
                (true, true) => format!("{}.0.0.0", b.1),
                (false, _) => b.1.clone(),
            };
            UserAgentBrandVersion::new(b.0.clone(), version)
        };
        let or = |a: &Option<String>, b: &str| a.clone().unwrap_or_else(|| b.to_owned());
        UserAgentMetadata {
            brands: Some(self.brands.iter().map(|b| brand(b, false)).collect()),
            full_version_list: Some(self.brands.iter().map(|b| brand(b, true)).collect()),
            platform: or(&spoof.ua_platform, &self.platform),
            platform_version: or(&spoof.platform_version, &self.platform_version),
            architecture: or(&spoof.architecture, &self.architecture),
            model: String::new(),
            mobile: false,
            bitness: Some(if self.bitness.is_empty() {
                "64".into()
            } else {
                self.bitness.clone()
            }),
            wow64: Some(false),
            form_factors: Some(vec!["Desktop".into()]),
        }
    }
}

/// `uk-UA` becomes `uk-UA,uk;q=0.9`, like a real browser sends.
fn accept_language(locale: &str) -> String {
    match locale.split_once('-') {
        Some((lang, _)) => format!("{locale},{lang};q=0.9"),
        None => locale.to_owned(),
    }
}

/// The JSON handed to `stealth.js`.
fn stealth_config(opts: &LaunchOptions) -> Value {
    let s = &opts.spoof;
    let languages: Vec<String> = match opts.locale.as_deref() {
        Some(l) => match l.split_once('-') {
            Some((lang, _)) => vec![l.to_owned(), lang.to_owned()],
            None => vec![l.to_owned()],
        },
        None => Vec::new(),
    };
    let screen = opts.window_size.map(|(w, h)| {
        // macOS keeps a menu bar, Windows a task bar.
        let taskbar = match s.ua_platform.as_deref() {
            Some("macOS") => 25,
            Some("Windows") => 40,
            _ => 0,
        };
        serde_json::json!({ "w": w, "h": h, "taskbar": taskbar })
    });
    serde_json::json!({
        "deviceMemory": s.device_memory,
        "webglVendor": s.webgl_vendor,
        "webglRenderer": s.webgl_renderer,
        "noiseSeed": s.noise_seed.map(|n| n & 0xffff_ffff),
        "languages": languages,
        "screen": screen,
    })
}

/// Chrome ignores credentials in `--proxy-server`, so split them off and
/// answer the proxy's auth challenge over CDP instead.
/// The recorder with its target generator and finder filled in.
fn recorder_js() -> String {
    let targetgen = TARGETGEN_JS.replace("__WEAVE_FIND__", input::find_fn());
    RECORDER_JS.replace("/*__WEAVE_TARGETGEN__*/", &targetgen)
}

/// Base switches plus the user's, with repeated `--enable-features` /
/// `--disable-features` (and the blink variants) merged into one each:
/// Chrome only reads the last of a repeated switch.
fn merge_feature_args(base: &[&str], extra: &[String]) -> Vec<String> {
    const LISTS: [&str; 4] = [
        "--enable-features=",
        "--disable-features=",
        "--enable-blink-features=",
        "--disable-blink-features=",
    ];
    let mut out: Vec<String> = Vec::new();
    for arg in base
        .iter()
        .map(|s| s.to_string())
        .chain(extra.iter().cloned())
    {
        let Some(prefix) = LISTS.iter().find(|p| arg.starts_with(**p)) else {
            out.push(arg);
            continue;
        };
        let items = &arg[prefix.len()..];
        match out.iter_mut().find(|a| a.starts_with(prefix)) {
            Some(existing) => {
                for item in items.split(',').filter(|i| !i.is_empty()) {
                    if !existing[prefix.len()..].split(',').any(|e| e == item) {
                        existing.push(',');
                        existing.push_str(item);
                    }
                }
            }
            None => out.push(arg),
        }
    }
    out
}

fn split_proxy_auth(url: &str) -> (String, Option<(String, String)>) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return (url.to_owned(), None);
    };
    match rest.rsplit_once('@') {
        Some((auth, host)) => {
            let (user, pass) = auth.split_once(':').unwrap_or((auth, ""));
            (
                format!("{scheme}://{host}"),
                Some((user.to_owned(), pass.to_owned())),
            )
        }
        None => (url.to_owned(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::{accept_language, merge_feature_args, split_proxy_auth};

    #[test]
    fn builds_accept_language() {
        assert_eq!(accept_language("uk-UA"), "uk-UA,uk;q=0.9");
        assert_eq!(accept_language("en"), "en");
    }

    #[test]
    fn storage_and_isolation_are_independent() {
        use super::{LaunchOptions, launch_args};
        use weave_schema::profile::{Keyring, Storage, StorageMode};
        let mut opts = LaunchOptions::default();
        let legacy = launch_args(&opts);
        assert!(legacy.iter().any(|s| s == "--use-mock-keychain"));
        assert!(legacy.iter().any(|s| s == "--password-store=basic"));
        assert!(legacy.iter().any(|s| s.contains("site-per-process")));
        opts.site_isolation = true;
        opts.storage = Some(Storage {
            mode: StorageMode::Shareable,
            keyring: None,
        });
        let shared = launch_args(&opts);
        assert!(shared.iter().any(|s| s == "--password-store=basic"));
        assert!(!shared.iter().any(|s| s.contains("site-per-process")
            || s.contains("IsolateOrigins")
            || s.contains("disable-site-isolation")));
        opts.storage = Some(Storage {
            mode: StorageMode::Private,
            keyring: None,
        });
        let private = launch_args(&opts);
        assert!(
            !private
                .iter()
                .any(|s| s.contains("mock-keychain") || s.contains("password-store"))
        );
        assert!(
            private
                .iter()
                .any(|s| s == "--disable-client-side-phishing-detection")
        );
        opts.storage.as_mut().unwrap().keyring = Some(Keyring::Libsecret);
        assert!(
            launch_args(&opts)
                .iter()
                .any(|s| s == "--password-store=gnome-libsecret")
        );
    }

    #[test]
    fn merges_feature_switches() {
        let out = merge_feature_args(
            &["--a", "--disable-features=X,Y"],
            &["--disable-features=Y,Z".into(), "--b".into()],
        );
        assert_eq!(out, vec!["--a", "--disable-features=X,Y,Z", "--b"]);
    }

    #[test]
    fn splits_proxy_credentials() {
        assert_eq!(
            split_proxy_auth("socks5://1.2.3.4:1080"),
            ("socks5://1.2.3.4:1080".into(), None)
        );
        assert_eq!(
            split_proxy_auth("http://bob:p@ss@proxy:8080"),
            (
                "http://proxy:8080".into(),
                Some(("bob".into(), "p@ss".into()))
            )
        );
    }
}
