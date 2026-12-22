//! Step help shared by MCP and REST. The schema catalogue owns the step
//! names, required parameters, descriptions and graph edges.
mod examples;

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;
use weave_schema::{step_docs, steps};

use crate::AppError;

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StepHelp {
    #[serde(rename = "type")]
    kind: &'static str,
    description: &'static str,
    execution_context: &'static str,
    parameters: BTreeMap<&'static str, StepParameter>,
    branches: &'static [&'static str],
    terminal: bool,
    result: &'static str,
    timeout: StepTimeout,
    /// A scenario step. Edge IDs stand for neighbouring steps.
    example: Value,
}

#[derive(Serialize, JsonSchema)]
struct StepParameter {
    #[serde(rename = "type")]
    label: &'static str,
    required: bool,
    description: &'static str,
}

pub(crate) fn lookup(kind: &str) -> Result<StepHelp, AppError> {
    let def =
        steps::lookup(kind).ok_or_else(|| AppError::NotFound(format!("step type '{kind}'")))?;
    let doc =
        step_docs::doc(kind).ok_or_else(|| AppError::NotFound(format!("help for '{kind}'")))?;
    let mut parameters = BTreeMap::new();
    for &(name, help) in doc.params.iter().chain(extra_params(kind)) {
        parameters.insert(
            name,
            StepParameter {
                label: parameter_type(kind, name),
                required: def.required.contains(&name),
                description: help,
            },
        );
    }
    let timeout = timeout(kind);
    if waits_for_target(kind) {
        parameters.insert(
            "wait",
            StepParameter {
                label: "boolean",
                required: false,
                description: "Wait for the primary target before acting (default true).",
            },
        );
    }
    Ok(StepHelp {
        kind: def.kind,
        description: doc.summary,
        execution_context: match kind {
            "ext.runScript" => "browser",
            "data.parse" => "weave for JSONPath, browser for CSS and XPath",
            "net.download" => "weave for a URL, browser for a target",
            "captcha.solve" => "weave and browser",
            _ if kind.starts_with("page.")
                || kind.starts_with("input.")
                || kind.starts_with("browser.") =>
            {
                "browser"
            }
            _ => "weave",
        },
        parameters,
        branches: def.branches,
        terminal: def.terminal,
        result: result(kind),
        timeout,
        example: examples::example(kind),
    })
}

/// Preserve all fields consumed by existing clients.
pub(crate) fn catalogue(detailed: bool) -> Value {
    let mut entries = steps::catalogue_json();
    for entry in entries.as_array_mut().expect("step catalogue is an array") {
        let summary = entry["summary"].as_str().unwrap_or_default();
        let first = summary.find(". ").map_or(summary, |end| &summary[..=end]);
        entry["description"] = Value::from(first);
        if detailed {
            let kind = entry["type"].as_str().expect("step type");
            let help = lookup(kind).expect("catalogue step has help");
            let Value::Object(fields) = serde_json::to_value(help).expect("serializable step help")
            else {
                unreachable!()
            };
            entry.as_object_mut().expect("step entry").extend(fields);
        }
    }
    entries
}

fn parameter_type(kind: &str, name: &str) -> &'static str {
    match (kind, name) {
        ("flow.forEach", "index") => "string",
        ("data.parse", "json") => "string",
        ("input.uploadFile", "path") => "string or array of strings",
        ("data.set" | "data.global", "value") | ("data.parse", "input") | (_, "body" | "items") => {
            "JSON value"
        }
        ("data.text", "input") | ("data.list", "value") => "string or array",
        ("data.text", "min" | "max") | (_, "x" | "y" | "by") => "number",
        (_, "target" | "to" | "inputTarget") => "target (string or object)",
        (
            _,
            "index" | "width" | "height" | "group" | "length" | "start" | "max" | "times" | "ms"
            | "port" | "minValidSec" | "lookBackSec" | "pollMs",
        ) => "integer",
        (
            _,
            "human" | "fullPage" | "all" | "lines" | "random" | "unique" | "header" | "append"
            | "allowFail" | "first" | "xml" | "regex" | "asBrowser" | "tls" | "apply" | "json"
            | "finish" | "cancelOnTimeout",
        ) => "boolean",
        (_, "cookies") => "string, array or object",
        (_, "row" | "rows" | "values") => "array, object or template",
        (_, "params") => "array, template or single value",
        (_, "args") => "array",
        (_, "arguments") => "object or JSON string",
        (_, "headers" | "where" | "set" | "cases" | "inputs" | "env") => "object",
        _ => "string",
    }
}

/// Additional options and execution details used by the runner.
fn extra_params(kind: &str) -> &'static [(&'static str, &'static str)] {
    match kind {
        "browser.waitFor" => &[("target", "Element selector or target object to wait for.")],
        "browser.switchTab" => &[("index", "Zero-based tab number.")],
        "browser.exportCookies" => &[(
            "into",
            "Variable for the cookie array. Can be combined with path.",
        )],
        "page.evaluate" => &[(
            "script",
            "JavaScript in the active tab's main frame. Weave expands templates before evaluation. Chrome awaits promises. Exceptions fail the step and navigation can invalidate the execution context.",
        )],
        "ext.script" => &[(
            "script",
            "JavaScript body in Weave with access to vars and inputs. No DOM or template expansion in the code. Supply script or file.",
        )],
        "ext.runScript" => &[(
            "script",
            "Async JavaScript body in the active page with vars and inputs. Supply script or file. No template expansion in the code.",
        )],
        "ext.exec" => &[
            ("json", "Parse stdout as JSON into the result's json field."),
            ("allowFail", "Keep going after a nonzero exit code."),
        ],
        "flow.call" => &[(
            "allowFail",
            "Continue after a child scenario reports failure.",
        )],
        "net.httpRequest" => &[(
            "asBrowser",
            "Use the browser's cookies, user agent and proxy (default true).",
        )],
        "net.download" => &[
            ("method", "HTTP method for direct downloads."),
            ("body", "Body for direct downloads."),
            ("headers", "Headers for direct downloads."),
            (
                "asBrowser",
                "Use browser settings for direct downloads (default true).",
            ),
            ("into", "Variable for download metadata, including path."),
        ],
        "data.appendFile" => &[(
            "text",
            "Text to append. Weave adds a newline after the text.",
        )],
        "data.regex" => &[(
            "group",
            "Capture group, defaulting to the first group if present or the entire match otherwise.",
        )],
        "data.list" => &[
            ("index", "Zero-based position to get or take."),
            ("first", "Add at the beginning."),
        ],
        "data.table" => &[
            ("index", "Zero-based position among matching rows."),
            ("random", "Choose a random matching row."),
            ("all", "Return all matching rows for find."),
        ],
        "data.global" => &[
            ("value", "Value to store or fallback for get."),
            ("by", "Amount to add for incr (default 1)."),
        ],
        "data.parse" => &[("xml", "Parse XML for CSS or XPath selection.")],
        "data.text" => &[
            ("find", "Text or pattern for replace."),
            ("with", "Replacement text."),
            ("regex", "Interpret find as a regular expression."),
            ("separator", "Separator for split or join."),
            ("start", "Starting character for substring."),
            ("left", "Opening delimiter for between."),
            ("right", "Closing delimiter for between."),
            ("format", "Date format for now."),
        ],
        "data.sheets" => &[
            ("apiBase", "Override the Sheets API base URL."),
            ("tokenUrl", "Override the token endpoint."),
        ],
        "data.excelWrite" => &[("into", "Variable for the number of rows written.")],
        "captcha.solve" => &[(
            "apply",
            "Apply the returned solution to the page (default true).",
        )],
        "otp.email" => &[("tls", "Connect over TLS (default true).")],
        "otp.sms" => &[
            ("cancelOnTimeout", "Cancel the rental on timeout."),
            ("finish", "Finish the rental after receiving the code."),
        ],
        _ => &[],
    }
}

#[derive(Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
struct StepTimeout {
    /// Whether this operation reads the step's top-level timeoutMs.
    configurable: bool,
    default_ms: Option<u64>,
    applies_to: &'static str,
}

fn waits_for_target(kind: &str) -> bool {
    matches!(
        kind,
        "input.click"
            | "input.type"
            | "input.hover"
            | "input.drag"
            | "input.selectOption"
            | "input.uploadFile"
            | "input.scroll"
            | "page.extract"
    )
}

fn timeout(kind: &str) -> StepTimeout {
    let (default_ms, applies_to) = match kind {
        "browser.waitFor" => (Some(10_000), "Waiting for the target."),
        _ if waits_for_target(kind) => (
            Some(weave_exec::ELEMENT_WAIT_MS),
            "Waiting for the primary target when present. Set params.wait to false to skip this wait.",
        ),
        "net.httpRequest" | "net.download" => (Some(60_000), "HTTP request or download."),
        "ext.script" => (Some(60_000), "Local JavaScript execution."),
        "ext.exec" => (Some(60_000), "Program execution."),
        "ext.mcpCall" => (Some(120_000), "MCP operation."),
        "captcha.solve" => (Some(180_000), "Waiting for a solution."),
        "otp.email" => (Some(120_000), "Polling for mail."),
        "otp.sms" => (Some(300_000), "Polling for an SMS."),
        "flow.wait" => (None, "The delay is set by params.ms."),
        _ => (
            None,
            "This step does not use timeoutMs. Underlying operations may have their own limits.",
        ),
    };
    StepTimeout {
        configurable: default_ms.is_some(),
        default_ms,
        applies_to,
    }
}

fn result(kind: &str) -> &'static str {
    match kind {
        "browser.navigate" => "Sets pageUrl to the final URL after navigation.",
        "browser.newTab" => "Sets tabIndex to the new tab's index.",
        "browser.switchTab" => "Sets tabIndex and pageUrl for the selected tab.",
        "browser.exportCookies" => {
            "Writes the cookie array to into (default cookies when path is absent). With path, saves a file and sets a variable only if into is supplied."
        }
        "browser.importCookies" | "browser.clearCookies" => {
            "Optional into receives the number of cookies affected."
        }
        "page.extract" => {
            "Required into receives trimmed text or the current value of a form control."
        }
        "page.screenshot" | "page.save" | "data.appendFile" => {
            "Writes to path. No result variable."
        }
        "page.evaluate" => {
            "Optional into receives the JSON value, including arrays and objects. Without into the return value is discarded."
        }
        "net.download" => {
            "Saves to path. Optional into receives a metadata object including the path."
        }
        "net.httpRequest" => {
            "into defaults to response and receives the HTTP response including status, headers and body."
        }
        "data.set" => "Sets the variable named by name to value.",
        "data.regex" => "Required into receives the match or a list of matches with all enabled.",
        "data.readFile" => "Required into receives the text or a list of lines.",
        "data.list" => {
            "into overrides the operation's default variable. get/take use item, count uses count, contains uses found, remove uses removed and read uses list. Other operations set no variable."
        }
        "data.table" => {
            "into overrides the default variable. get/take/find use row, read and find with all use rows, count uses count, update uses updated and remove uses removed."
        }
        "data.global" => {
            "Except for set, the operation stores its result in into, defaulting to name."
        }
        "data.parse" => "Required into receives the selected value or a list with all enabled.",
        "data.text" => "Required into receives the operation's result.",
        "data.fake" => "into defaults to person and receives the generated object.",
        "data.excelRead" => "Required into receives the list of rows.",
        "data.excelWrite" => "Writes the workbook to path. Optional into receives the row count.",
        "data.sql" => "into defaults to rows and receives query rows or the affected row count.",
        "data.sheets" => {
            "Read results default to rows. Supply into to capture the result of a write or rename the read result."
        }
        "flow.loop" => "Sets the one-based iteration variable named by counter (default loop).",
        "flow.forEach" => {
            "Sets as (default item) and the zero-based index variable (default index)."
        }
        "flow.retry" => "Increments the variable named by counter.",
        "flow.call" => {
            "into defaults to call and receives the child status, message and variables."
        }
        "flow.end" => "Returns the job status and message.",
        "ext.runScript" => {
            "Object properties merge into job variables. Other non-null values go to scriptResult. No into parameter."
        }
        "ext.script" => {
            "Object properties merge into job variables. Other non-null values go to into (default scriptResult). Log lines go to scriptLog."
        }
        "ext.exec" => {
            "into defaults to exec and receives code, stdout and stderr, plus json when requested."
        }
        "ext.mcpCall" => "into defaults to mcp and receives the MCP response object.",
        "captcha.solve" => "into defaults to captcha and receives the answer.",
        "otp.totp" => "into defaults to otp and receives the code.",
        "otp.email" => {
            "into defaults to otp and receives the code. The same name plus Mail holds message metadata."
        }
        "otp.smsNumber" => "into defaults to sms and receives the number and rental ID.",
        "otp.sms" => {
            "into defaults to otp and receives the code. The same name plus Text holds the message."
        }
        _ => "No result variable.",
    }
}
