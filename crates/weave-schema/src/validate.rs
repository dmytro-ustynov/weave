//! Graph checks that the JSON Schema cannot express.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;

use crate::{Scenario, steps};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// One problem found in a scenario, tied to a step when possible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    pub message: String,
}

impl Issue {
    fn error(step: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            step: step.map(str::to_owned),
            message: message.into(),
        }
    }
    fn warning(step: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            step: step.map(str::to_owned),
            message: message.into(),
        }
    }
}

/// Check a scenario. An empty result means it is valid.
pub fn validate(s: &Scenario) -> Vec<Issue> {
    let mut issues = Vec::new();
    let mut ids: HashMap<&str, usize> = HashMap::new();

    for (i, step) in s.steps.iter().enumerate() {
        if step.id.is_empty() {
            issues.push(Issue::error(None, format!("step #{i} has an empty id")));
        } else if ids.insert(&step.id, i).is_some() {
            issues.push(Issue::error(Some(&step.id), "duplicate step id"));
        }
    }

    if !ids.contains_key(s.start.as_str()) {
        issues.push(Issue::error(
            None,
            format!("start step '{}' does not exist", s.start),
        ));
    }
    if let Some(goto) = s.on_error.as_ref().and_then(|p| p.goto.as_deref())
        && !ids.contains_key(goto)
    {
        issues.push(Issue::error(
            None,
            format!("onError.goto '{goto}' does not exist"),
        ));
    }

    for step in &s.steps {
        let id = Some(step.id.as_str());
        for (edge, target) in step.edges() {
            if !ids.contains_key(target) {
                issues.push(Issue::error(
                    id,
                    format!("{edge} points to unknown step '{target}'"),
                ));
            }
        }
        let Some(def) = steps::lookup(&step.kind) else {
            issues.push(Issue::error(
                id,
                format!("unknown step type '{}'", step.kind),
            ));
            continue;
        };
        for key in def.required {
            if step.params.get(key).is_none() {
                issues.push(Issue::error(id, format!("missing required param '{key}'")));
            }
        }
        if step.kind == "net.download"
            && (step.params.get("url").is_some() == step.params.get("target").is_some())
        {
            issues.push(Issue::error(
                id,
                "net.download needs either 'url' or 'target' (an element to click)",
            ));
        }
        if step.kind == "flow.retry"
            && let Some(goto) = step.params.get("goto").and_then(|v| v.as_str())
            && !ids.contains_key(goto)
        {
            issues.push(Issue::error(
                id,
                format!("goto points to unknown step '{goto}'"),
            ));
        }
        if step.kind == "flow.switch" {
            match step.params.get("cases") {
                Some(serde_json::Value::Object(cases)) => {
                    for (value, to) in cases {
                        match to.as_str() {
                            Some(to) if ids.contains_key(to) => {}
                            _ => issues.push(Issue::error(
                                id,
                                format!("case '{value}' points to unknown step {to}"),
                            )),
                        }
                    }
                }
                _ => issues.push(Issue::error(
                    id,
                    "cases must be an object: {\"value\": \"stepId\", ...}",
                )),
            }
        }
        for branch in def.branches {
            let present = step.edges().any(|(e, _)| e == *branch);
            if !present && *branch != "onExhausted" {
                issues.push(Issue::error(
                    id,
                    format!("{} needs a '{branch}' edge", step.kind),
                ));
            }
        }
        if !def.terminal && def.branches.is_empty() && step.next.is_none() {
            issues.push(Issue::warning(
                id,
                "no 'next' edge; the run ends after this step",
            ));
        }
    }

    for id in unreachable(s, &ids) {
        issues.push(Issue::warning(Some(id), "step is never reached from start"));
    }
    issues
}

fn unreachable<'a>(s: &'a Scenario, ids: &HashMap<&'a str, usize>) -> Vec<&'a str> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut queue: VecDeque<&str> = VecDeque::new();
    if ids.contains_key(s.start.as_str()) {
        queue.push_back(&s.start);
    }
    if let Some(goto) = s.on_error.as_ref().and_then(|p| p.goto.as_deref()) {
        queue.push_back(goto);
    }
    while let Some(id) = queue.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        let Some(&i) = ids.get(id) else { continue };
        let step = &s.steps[i];
        queue.extend(step.edges().map(|(_, t)| t));
        if let Some(goto) = step.params.get("goto").and_then(|v| v.as_str()) {
            queue.push_back(goto);
        }
        if let Some(serde_json::Value::Object(cases)) = step.params.get("cases") {
            queue.extend(cases.values().filter_map(|v| v.as_str()));
        }
    }
    s.steps
        .iter()
        .map(|st| st.id.as_str())
        .filter(|id| !seen.contains(id))
        .collect()
}
