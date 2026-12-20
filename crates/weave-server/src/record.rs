//! Turn recorded browser actions into scenario steps.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

/// A page load this long after the last user action counts as typed in the
/// address bar; sooner, it was caused by that action and is not a step.
const CAUSED_BY_ACTION_MS: i64 = 2500;

/// Steps made from a recording, plus inputs they refer to.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Recorded {
    /// Scenario steps without `next`; the editor chains them.
    pub steps: Vec<Value>,
    /// Inputs to add to the scenario (passwords are never stored in steps).
    pub inputs: BTreeMap<String, Value>,
    /// Raw actions as the browser reported them.
    pub actions: usize,
}

pub fn to_steps(actions: &[Value]) -> Recorded {
    let mut out = Recorded {
        actions: actions.len(),
        ..Default::default()
    };
    let mut last_action_at: Option<i64> = None;
    let mut n = 0;
    let mut id = |kind: &str| {
        n += 1;
        format!("rec{n}-{kind}")
    };
    for a in actions {
        let at = a["at"].as_i64().unwrap_or_default();
        // Old recorders sent a CSS string; now it is a target object
        // (often an `any` list of fallbacks).
        let target = match &a["target"] {
            Value::String(css) => Some(json!({ "css": css })),
            Value::Object(_) => Some(a["target"].clone()),
            _ => None,
        };
        match a["kind"].as_str().unwrap_or_default() {
            "load" => {
                let url = a["url"].as_str().unwrap_or_default();
                let caused = last_action_at.is_some_and(|t| at - t < CAUSED_BY_ACTION_MS);
                let internal = url.is_empty()
                    || url == "about:blank"
                    || url.starts_with("chrome:")
                    || url.starts_with("devtools:");
                if !caused && !internal {
                    // Two loads in a row (a redirect): keep the last URL only.
                    if let Some(prev) = out.steps.last_mut()
                        && prev["type"] == "browser.navigate"
                        && last_action_at.is_none()
                    {
                        prev["params"]["url"] = json!(url);
                        continue;
                    }
                    out.steps.push(json!({
                        "id": id("open"),
                        "type": "browser.navigate",
                        "params": { "url": url }
                    }));
                }
                last_action_at = None;
                continue;
            }
            "click" => {
                let Some(target) = target else { continue };
                out.steps.push(json!({
                    "id": id("click"),
                    "type": "input.click",
                    "params": { "target": target }
                }));
            }
            "type" => {
                let Some(target) = target else { continue };
                let sensitive = a["sensitive"].as_bool().unwrap_or(false);
                let text = if sensitive {
                    out.inputs.insert(
                        "password".into(),
                        json!({ "type": "string", "required": true, "description": "Recorded password field" }),
                    );
                    json!("{{inputs.password}}")
                } else {
                    a["text"].clone()
                };
                // Re-typing into the same field replaces the earlier text.
                if let Some(prev) = out.steps.last_mut()
                    && prev["type"] == "input.type"
                    && prev["params"]["target"] == target
                {
                    prev["params"]["text"] = text;
                } else {
                    out.steps.push(json!({
                        "id": id("type"),
                        "type": "input.type",
                        "params": { "target": target, "text": text }
                    }));
                }
            }
            "press" => {
                let key = a["key"].as_str().unwrap_or_default();
                // Tab only moves focus; the next action names its own target.
                if key.is_empty() || key == "Tab" {
                    continue;
                }
                out.steps.push(json!({
                    "id": id("press"),
                    "type": "input.press",
                    "params": { "key": key }
                }));
            }
            "select" => {
                let Some(target) = target else { continue };
                out.steps.push(json!({
                    "id": id("select"),
                    "type": "input.selectOption",
                    "params": { "target": target, "value": a["value"].clone() }
                }));
            }
            _ => continue,
        }
        last_action_at = Some(at);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_a_login_recording() {
        let actions = vec![
            json!({"kind":"load","url":"about:blank","at":0}),
            json!({"kind":"load","url":"https://x.test/login","at":100}),
            json!({"kind":"type","target":"#email","text":"a","at":200}),
            json!({"kind":"type","target":"#email","text":"a@b.c","at":300}),
            json!({"kind":"type","target":"#pw","text":"hunter2","sensitive":true,"at":400}),
            json!({"kind":"press","key":"Tab","at":450}),
            json!({"kind":"click","target":"form button[type=\"submit\"]","at":500}),
            json!({"kind":"load","url":"https://x.test/home","at":900}),
            json!({"kind":"select","target":"select[name=\"lang\"]","value":"uk","at":9000}),
            json!({"kind":"load","url":"https://x.test/other","at":20000}),
        ];
        let r = to_steps(&actions);
        let kinds: Vec<_> = r
            .steps
            .iter()
            .map(|s| s["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            kinds,
            [
                "browser.navigate",
                "input.type",
                "input.type",
                "input.click",
                "input.selectOption",
                "browser.navigate"
            ]
        );
        assert_eq!(r.steps[0]["params"]["url"], "https://x.test/login");
        assert_eq!(r.steps[1]["params"]["text"], "a@b.c");
        assert_eq!(r.steps[2]["params"]["text"], "{{inputs.password}}");
        assert!(r.inputs.contains_key("password"));
        assert!(!r.steps.iter().any(|s| s.to_string().contains("hunter2")));
        assert_eq!(r.steps[5]["params"]["url"], "https://x.test/other");
    }

    #[test]
    fn keeps_target_objects_with_fallbacks_and_frames() {
        let t = json!({"any": ["#go", {"role": "button", "name": "Go", "exact": true}], "frame": "#pay"});
        let r = to_steps(&[
            json!({"kind":"load","url":"https://x.test/","at":0}),
            json!({"kind":"click","target":t,"at":100}),
        ]);
        assert_eq!(r.steps[1]["params"]["target"], t);
    }
}
