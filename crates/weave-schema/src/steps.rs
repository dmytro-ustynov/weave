//! Catalogue of built-in step types and their required parameters.

/// A built-in step type.
#[derive(Debug, Clone, Copy)]
pub struct StepDef {
    pub kind: &'static str,
    /// Parameters that must be present in `params`.
    pub required: &'static [&'static str],
    /// Outgoing edges this step type uses besides `next` and `onError`.
    pub branches: &'static [&'static str],
    /// True if the step ends the scenario (no `next` expected).
    pub terminal: bool,
}

const fn def(kind: &'static str, required: &'static [&'static str]) -> StepDef {
    StepDef {
        kind,
        required,
        branches: &[],
        terminal: false,
    }
}

/// Every step type this build knows.
pub const CATALOGUE: &[StepDef] = &[
    def("browser.navigate", &["url"]),
    def("browser.back", &[]),
    def("browser.reload", &[]),
    def("browser.newTab", &[]),
    def("browser.switchTab", &["index"]),
    def("browser.closeTab", &[]),
    def("browser.setViewport", &["width", "height"]),
    def("browser.waitFor", &["target"]),
    def("browser.exportCookies", &[]),
    def("browser.importCookies", &[]),
    def("browser.clearCookies", &[]),
    def("browser.clearStorage", &[]),
    def("input.click", &["target"]),
    def("input.type", &["target", "text"]),
    def("input.press", &["key"]),
    def("input.hover", &["target"]),
    // `to` (a target) or `x`/`y` pixels from the start.
    def("input.drag", &["target"]),
    def("input.scroll", &[]),
    def("input.selectOption", &["target", "value"]),
    def("input.uploadFile", &["target", "path"]),
    def("page.extract", &["target", "into"]),
    def("page.screenshot", &["path"]),
    def("page.save", &["format", "path"]),
    def("page.evaluate", &["script"]),
    // `url` to fetch directly, or `target` to click and catch the download.
    def("net.download", &["path"]),
    def("net.httpRequest", &["url"]),
    def("data.set", &["name", "value"]),
    def("data.regex", &["input", "pattern", "into"]),
    def("data.appendFile", &["path", "text"]),
    def("data.readFile", &["path", "into"]),
    // Lists (text files, a line per item) and tables (CSV) shared by every
    // job of a run: take, add, count, ...
    def("data.list", &["op", "path"]),
    def("data.table", &["op", "path"]),
    // Values and counters shared by every job of a run.
    def("data.global", &["op", "name"]),
    // JSONPath on JSON, XPath or CSS on HTML/XML.
    def("data.parse", &["input", "into"]),
    // Spintax, random strings, transliteration, case, split, hashes, math.
    def("data.text", &["op", "into"]),
    // A made-up person: names, login, email, password, birthday.
    def("data.fake", &[]),
    def("data.excelRead", &["path", "into"]),
    def("data.excelWrite", &["path", "rows"]),
    def("data.sql", &["url", "query"]),
    def("data.sheets", &["op", "spreadsheet", "range"]),
    StepDef {
        kind: "flow.if",
        required: &["condition"],
        branches: &["then", "else"],
        terminal: false,
    },
    StepDef {
        kind: "flow.retry",
        required: &["counter", "max", "goto"],
        branches: &["onExhausted"],
        terminal: false,
    },
    // Repeat `body` `times` times, or while `while` holds; then `next`.
    StepDef {
        kind: "flow.loop",
        required: &[],
        branches: &["body"],
        terminal: false,
    },
    // Run `body` once per item of `items` (a list, or a template naming one).
    StepDef {
        kind: "flow.forEach",
        required: &["items"],
        branches: &["body"],
        terminal: false,
    },
    // Jump to `cases[value]`, else to `else` (or `next`).
    def("flow.switch", &["value", "cases"]),
    def("flow.wait", &["ms"]),
    def("flow.call", &["scenario"]),
    StepDef {
        kind: "flow.end",
        required: &[],
        branches: &[],
        terminal: true,
    },
    def("ext.runScript", &[]),
    def("ext.script", &[]),
    def("ext.exec", &[]),
    def("ext.mcpCall", &[]),
    // kind: recaptchaV2 | recaptchaV3 | hcaptcha | turnstile | image
    def("captcha.solve", &["kind", "apiKey"]),
    def("otp.totp", &["secret"]),
    def("otp.email", &["host", "user", "password"]),
    def("otp.smsNumber", &["service", "apiKey", "product"]),
    def("otp.sms", &["service", "apiKey", "id"]),
];

/// Look up a step type by name.
pub fn lookup(kind: &str) -> Option<&'static StepDef> {
    CATALOGUE.iter().find(|d| d.kind == kind)
}

/// The catalogue as JSON for the API, MCP and editor: each type with its
/// summary, its params (name, required, help) and its branch edges.
pub fn catalogue_json() -> serde_json::Value {
    let types = CATALOGUE.iter().map(|d| {
        let doc = crate::step_docs::doc(d.kind);
        let mut params: Vec<serde_json::Value> = doc
            .map(|doc| doc.params)
            .unwrap_or_default()
            .iter()
            .map(|(name, help)| serde_json::json!({ "name": name, "required": d.required.contains(name), "help": help }))
            .collect();
        for r in d.required {
            if !params.iter().any(|p| p["name"] == *r) {
                params.push(serde_json::json!({ "name": r, "required": true, "help": "" }));
            }
        }
        serde_json::json!({
            "type": d.kind,
            "summary": doc.map(|doc| doc.summary).unwrap_or_default(),
            "requiredParams": d.required,
            "params": params,
            "branches": d.branches,
            "terminal": d.terminal,
        })
    });
    serde_json::Value::Array(types.collect())
}
