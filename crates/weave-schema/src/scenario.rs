use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A scenario file: a graph of steps plus its inputs and variables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Scenario {
    /// URL of the JSON Schema this file follows (editor hint only).
    #[serde(rename = "$schema", default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<String>,
    /// File format version; see `weave_schema::FORMAT_VERSION`.
    pub format_version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Named inputs supplied by the caller (GUI, CLI, API or MCP).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub inputs: BTreeMap<String, InputSpec>,
    /// Scenario variables and their initial values.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variables: BTreeMap<String, Value>,
    /// What each variable is for, shown in the editor's Variables tab.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variable_notes: BTreeMap<String, String>,
    /// Which browser profile to run under.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileBinding>,
    /// Id of the first step.
    pub start: String,
    pub steps: Vec<Step>,
    /// Scenario-wide error handling, used when a step has no `onError`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<ErrorPolicy>,
    /// Files this scenario saves its results to, such as
    /// `"{{inputs.csvPath}}"`. Templates use input defaults; the editor lists
    /// these under the scenario's results. Ignored by the engine.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    /// Editor node positions; ignored by the engine.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layout: BTreeMap<String, [i32; 2]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputSpec {
    #[serde(rename = "type")]
    pub kind: InputType,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum InputType {
    String,
    Number,
    Boolean,
    /// Never written to logs; resolved from the secret store.
    Secret,
    List,
    Object,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProfileBinding {
    /// `"input"` (caller chooses), a profile id, or `"pool:<tag>"`.
    #[serde(rename = "use")]
    pub use_: String,
    /// Used when no profile is supplied, e.g. `"new:desktop-mac-chrome"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ErrorPolicy {
    #[serde(default)]
    pub screenshot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goto: Option<String>,
}

/// One node of the scenario graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Step {
    pub id: String,
    /// Step type, `family.action`, e.g. `browser.navigate`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Type-specific parameters; checked against the step catalogue.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub params: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    /// Branch taken when a `flow.if` condition is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<String>,
    /// Branch taken when a `flow.if` condition is false.
    #[serde(rename = "else", default, skip_serializing_if = "Option::is_none")]
    pub else_: Option<String>,
    /// Step to jump to if this step fails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_error: Option<String>,
    /// Step to jump to when a `flow.retry` runs out of attempts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_exhausted: Option<String>,
    /// First step of a loop's body (`flow.loop`, `flow.forEach`). The body's
    /// last step points back to the loop step; `next` runs when it is done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Line written to the run log after this step succeeds, such as
    /// `"Got {{title}} for {{inputs.email}}"`. Skipped when a `{{name}}` in it
    /// is missing or empty; `{{name?}}` is left blank instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
    /// Line written to the run log when this step fails, before `onError`.
    /// `{{lastError}}` holds the error. Same rules as `log`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_error: Option<String>,
    /// Free-text comment for people reading the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Per-step timeout in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl Step {
    /// Every step id this step can hand control to, with the edge name.
    pub fn edges(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("next", self.next.as_deref()),
            ("then", self.then.as_deref()),
            ("else", self.else_.as_deref()),
            ("onError", self.on_error.as_deref()),
            ("onExhausted", self.on_exhausted.as_deref()),
            ("body", self.body.as_deref()),
        ]
        .into_iter()
        .filter_map(|(name, target)| target.map(|t| (name, t)))
    }
}
