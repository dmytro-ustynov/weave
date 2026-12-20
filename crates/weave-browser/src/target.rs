//! Element targets: how a step names the element it acts on.
//!
//! In scenario files a target is a CSS string, or an object with one way of
//! finding the element plus optional modifiers:
//!
//! ```json
//! "#login"
//! "xpath=//button[.='Sign in']"
//! {"css": "form button[type=submit]"}
//! {"xpath": "//a[contains(., 'Next')]"}
//! {"text": "Sign in", "exact": true}
//! {"role": "button", "name": "Sign in"}
//! {"label": "Email"}
//! {"any": ["#login", {"text": "Sign in"}], "nth": 0}
//! {"css": "input[name=q]", "frame": "iframe#search"}
//! ```
//!
//! `any` is an ordered fallback list: the first way that finds something
//! wins, so a scenario keeps working when one selector breaks. `frame` is a
//! target for the `<iframe>` to look inside (frames nest). `nth` picks one of
//! several matches (0 = first, -1 = last). CSS selectors also look inside
//! open shadow roots when the page itself has no match, and `a >>> b` finds
//! `b` inside the shadow root of `a`.

use serde_json::{Map, Value, json};

use crate::{DriverError, Result};

/// One way of finding elements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Locator {
    Css(String),
    XPath(String),
    /// Visible text. Without `exact`, a case-insensitive substring match.
    Text {
        text: String,
        exact: bool,
    },
    /// ARIA role (explicit or implied by the tag) and accessible name.
    Role {
        role: String,
        name: Option<String>,
        exact: bool,
    },
    /// Form control by its label, `aria-label` or placeholder.
    Label {
        text: String,
        exact: bool,
    },
}

/// How to find an element. See the module docs for the file format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Tried in order; the first that matches anything wins.
    pub any: Vec<Locator>,
    /// Which match to use: 0 = first, negative counts from the end.
    pub nth: i64,
    /// The `<iframe>` to search in, if not the page itself.
    pub frame: Option<Box<Target>>,
    /// Only visible elements. Defaults to on for text, role and label.
    pub visible: Option<bool>,
}

impl Target {
    /// A plain CSS target.
    pub fn css(selector: impl Into<String>) -> Self {
        Self::one(Locator::Css(selector.into()))
    }

    pub fn one(l: Locator) -> Self {
        Self {
            any: vec![l],
            nth: 0,
            frame: None,
            visible: None,
        }
    }

    /// The CSS selector, if this is a single CSS target in the page itself.
    pub fn as_css(&self) -> Option<&str> {
        match (self.any.as_slice(), &self.frame) {
            ([Locator::Css(c)], None) if self.nth == 0 => Some(c),
            _ => None,
        }
    }

    /// Parse a target from scenario JSON.
    pub fn from_json(v: &Value) -> Result<Self> {
        match v {
            Value::String(s) => Ok(Self::one(Locator::from_short(s)?)),
            Value::Object(m) => {
                let any = match m.get("any") {
                    Some(Value::Array(list)) if !list.is_empty() => list
                        .iter()
                        .map(Locator::from_json)
                        .collect::<Result<Vec<_>>>()?,
                    Some(_) => return Err(bad(v, "'any' must be a non-empty list")),
                    None => vec![Locator::from_object(m, v)?],
                };
                let nth = match m.get("nth") {
                    None | Some(Value::Null) => 0,
                    Some(n) => n
                        .as_i64()
                        .or_else(|| n.as_str().and_then(|s| s.trim().parse().ok()))
                        .ok_or_else(|| bad(v, "'nth' must be a whole number"))?,
                };
                let frame = match m.get("frame") {
                    None | Some(Value::Null) => None,
                    Some(f) => Some(Box::new(Target::from_json(f)?)),
                };
                let visible = m.get("visible").and_then(Value::as_bool);
                Ok(Self {
                    any,
                    nth,
                    frame,
                    visible,
                })
            }
            _ => Err(bad(v, "a target is a CSS string or an object")),
        }
    }

    /// The scenario-file form of this target (the shortest one).
    pub fn to_json(&self) -> Value {
        let plain = self.nth == 0 && self.frame.is_none() && self.visible.is_none();
        if plain && let [Locator::Css(c)] = self.any.as_slice() {
            return Value::String(c.clone());
        }
        let mut m = match self.any.as_slice() {
            [one] => one.to_object(),
            many => {
                let mut m = Map::new();
                m.insert(
                    "any".into(),
                    Value::Array(many.iter().map(Locator::to_json).collect()),
                );
                m
            }
        };
        if self.nth != 0 {
            m.insert("nth".into(), json!(self.nth));
        }
        if let Some(f) = &self.frame {
            m.insert("frame".into(), f.to_json());
        }
        if let Some(v) = self.visible {
            m.insert("visible".into(), json!(v));
        }
        Value::Object(m)
    }

    /// What the in-page finder (`FIND_JS`) takes for this target, frames
    /// left out (they are resolved one level at a time).
    pub(crate) fn spec(&self) -> Value {
        json!({
            "any": self.any.iter().map(Locator::spec).collect::<Vec<_>>(),
            "nth": self.nth,
            "visible": self.visible,
        })
    }
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.to_json())
    }
}

impl Locator {
    /// A string target: CSS, or `xpath=…`, `//…`, `text=…`.
    fn from_short(s: &str) -> Result<Self> {
        let t = s.trim();
        if t.is_empty() {
            return Err(bad(&Value::String(s.into()), "empty selector"));
        }
        Ok(if let Some(x) = t.strip_prefix("xpath=") {
            Locator::XPath(x.to_owned())
        } else if t.starts_with("//") || t.starts_with("(//") {
            Locator::XPath(t.to_owned())
        } else if let Some(x) = t.strip_prefix("text=") {
            Locator::Text {
                text: x.to_owned(),
                exact: false,
            }
        } else {
            Locator::Css(s.to_owned())
        })
    }

    fn from_json(v: &Value) -> Result<Self> {
        match v {
            Value::String(s) => Self::from_short(s),
            Value::Object(m) => {
                if m.contains_key("frame") || m.contains_key("any") {
                    return Err(bad(
                        v,
                        "entries of 'any' cannot have their own 'frame' or 'any'",
                    ));
                }
                Self::from_object(m, v)
            }
            _ => Err(bad(v, "a target is a CSS string or an object")),
        }
    }

    fn from_object(m: &Map<String, Value>, whole: &Value) -> Result<Self> {
        let s = |k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned);
        let exact = m.get("exact").and_then(Value::as_bool).unwrap_or(false);
        if let Some(c) = s("css") {
            Ok(Locator::Css(c))
        } else if let Some(x) = s("xpath") {
            Ok(Locator::XPath(x))
        } else if let Some(text) = s("text") {
            Ok(Locator::Text { text, exact })
        } else if let Some(role) = s("role") {
            Ok(Locator::Role {
                role: role.to_ascii_lowercase(),
                name: s("name"),
                exact,
            })
        } else if let Some(text) = s("label") {
            Ok(Locator::Label { text, exact })
        } else {
            Err(bad(
                whole,
                "say how to find the element: css, xpath, text, role, label or any",
            ))
        }
    }

    fn to_object(&self) -> Map<String, Value> {
        let mut m = Map::new();
        match self {
            Locator::Css(c) => {
                m.insert("css".into(), json!(c));
            }
            Locator::XPath(x) => {
                m.insert("xpath".into(), json!(x));
            }
            Locator::Text { text, exact } => {
                m.insert("text".into(), json!(text));
                if *exact {
                    m.insert("exact".into(), json!(true));
                }
            }
            Locator::Role { role, name, exact } => {
                m.insert("role".into(), json!(role));
                if let Some(n) = name {
                    m.insert("name".into(), json!(n));
                }
                if *exact {
                    m.insert("exact".into(), json!(true));
                }
            }
            Locator::Label { text, exact } => {
                m.insert("label".into(), json!(text));
                if *exact {
                    m.insert("exact".into(), json!(true));
                }
            }
        }
        m
    }

    fn to_json(&self) -> Value {
        match self {
            Locator::Css(c) => Value::String(c.clone()),
            other => Value::Object(other.to_object()),
        }
    }

    fn spec(&self) -> Value {
        match self {
            Locator::Css(c) => json!({"kind": "css", "value": c}),
            Locator::XPath(x) => json!({"kind": "xpath", "value": x}),
            Locator::Text { text, exact } => json!({"kind": "text", "value": text, "exact": exact}),
            Locator::Role { role, name, exact } => {
                json!({"kind": "role", "value": role, "name": name, "exact": exact})
            }
            Locator::Label { text, exact } => {
                json!({"kind": "label", "value": text, "exact": exact})
            }
        }
    }
}

fn bad(v: &Value, why: &str) -> DriverError {
    DriverError::Unsupported(format!("target {v}: {why}"))
}

/// In-page finder, called on a `document` with `(spec, mode)`.
/// `mode` "find" returns the element (or null); "count" returns the number
/// of matches of each entry of `any`.
pub(crate) const FIND_JS: &str = include_str!("find.js");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_short_forms() {
        assert_eq!(Target::from_json(&json!("#a")).unwrap(), Target::css("#a"));
        assert_eq!(
            Target::from_json(&json!("//a[1]")).unwrap().any,
            vec![Locator::XPath("//a[1]".into())]
        );
        assert_eq!(
            Target::from_json(&json!("text=Next")).unwrap().any,
            vec![Locator::Text {
                text: "Next".into(),
                exact: false
            }]
        );
    }

    #[test]
    fn parses_objects_and_round_trips() {
        for v in [
            json!("#a"),
            json!({"css": "#a", "nth": -1}),
            json!({"role": "button", "name": "Go", "exact": true}),
            json!({"any": ["#a", {"text": "Sign in"}, {"label": "Email"}]}),
            json!({"xpath": "//input", "frame": {"css": "iframe", "frame": "#outer"}}),
            json!({"text": "Hi", "visible": false}),
        ] {
            let t = Target::from_json(&v).unwrap();
            let back = t.to_json();
            assert_eq!(Target::from_json(&back).unwrap(), t, "{v}");
        }
        assert_eq!(
            Target::from_json(&json!({"css": "#a"})).unwrap().to_json(),
            json!("#a")
        );
    }

    #[test]
    fn rejects_bad_targets() {
        assert!(Target::from_json(&json!({"nth": 1})).is_err());
        assert!(Target::from_json(&json!({"any": []})).is_err());
        assert!(Target::from_json(&json!({"any": [{"css": "a", "frame": "b"}]})).is_err());
        assert!(Target::from_json(&json!(5)).is_err());
        assert!(Target::from_json(&json!("  ")).is_err());
    }
}
