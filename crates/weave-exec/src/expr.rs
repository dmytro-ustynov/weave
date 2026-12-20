//! The small expression language used inside scenario files.
//!
//! * Templates: `"Hello {{inputs.name}}"`, `"{{vars.count}}"` or `"{{count}}"`
//!   (a bare name looks in variables first, then inputs).
//! * Conditions for `flow.if`: `left OP right` with OP one of `==`, `!=`,
//!   `contains`, `>`, `<`, `>=`, `<=`; or a single operand tested for
//!   truthiness. Operands are names, quoted strings or numbers.

use std::collections::BTreeMap;

use serde_json::Value;

pub struct Scope<'a> {
    pub inputs: &'a BTreeMap<String, Value>,
    pub vars: &'a BTreeMap<String, Value>,
    /// Built-in values: `run` (job number, attempt, ids, times), `now` and
    /// `today`. A variable or input of the same name wins.
    pub builtins: Option<&'a BTreeMap<String, Value>>,
    /// Source for `{{secret:name}}`; `None` means secrets are not allowed.
    pub secrets: Option<&'a weave_schema::Secrets>,
}

impl Scope<'_> {
    /// The value at a dotted path (`items`, `vars.rows.0.name`), typed.
    pub fn lookup(&self, path: &str) -> Option<&Value> {
        let mut parts = path.split('.');
        let head = parts.next()?;
        let mut value = match head {
            "inputs" => self.inputs.get(parts.next()?)?,
            "vars" => self.vars.get(parts.next()?)?,
            name => self
                .vars
                .get(name)
                .or_else(|| self.inputs.get(name))
                .or_else(|| self.builtins?.get(name))?,
        };
        for part in parts {
            value = match value {
                Value::Object(m) => m.get(part)?,
                Value::Array(a) => a.get(part.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        Some(value)
    }
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Replace every `{{ name }}` in `template`. Unknown names are an error.
pub fn render(template: &str, scope: &Scope) -> Result<String, String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find("}}")
            .ok_or_else(|| format!("unclosed '{{{{' in {template:?}"))?;
        let name = after[..end].trim();
        if let Some(secret) = name.strip_prefix("secret:") {
            let secrets = scope
                .secrets
                .ok_or_else(|| "secrets are not available here".to_owned())?;
            out.push_str(&secrets.lookup(secret.trim()).map_err(|e| e.to_string())?);
        } else {
            let value = scope
                .lookup(name)
                .ok_or_else(|| format!("unknown name '{name}'"))?;
            out.push_str(&as_text(value));
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Render a step's log line. Returns `None` when a `{{name}}` in it is
/// missing or empty, so the line is skipped; `{{name?}}` renders blank
/// instead. Never fails: a broken template is skipped too.
pub fn render_log(template: &str, scope: &Scope) -> Option<String> {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find("}}")?;
        let raw = after[..end].trim();
        let (name, optional) = match raw.strip_suffix('?') {
            Some(n) => (n.trim(), true),
            None => (raw, false),
        };
        let text = if let Some(secret) = name.strip_prefix("secret:") {
            scope.secrets.and_then(|s| s.lookup(secret.trim()).ok())
        } else {
            scope.lookup(name).map(as_text)
        }
        .filter(|t| !t.is_empty());
        match text {
            Some(t) => out.push_str(&t),
            None if optional => {}
            None => return None,
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Some(out)
}

const OPS: [&str; 7] = [" contains ", "==", "!=", ">=", "<=", ">", "<"];

/// Evaluate a `flow.if` condition.
pub fn condition(src: &str, scope: &Scope) -> Result<bool, String> {
    let src = src.trim();
    for op in OPS {
        if let Some((l, r)) = split_outside_quotes(src, op) {
            let l = operand(l.trim(), scope)?;
            let r = operand(r.trim(), scope)?;
            return Ok(compare(&l, op.trim(), &r));
        }
    }
    Ok(truthy(&operand(src, scope)?))
}

fn split_outside_quotes<'s>(src: &'s str, op: &str) -> Option<(&'s str, &'s str)> {
    let mut quote: Option<char> = None;
    for (i, c) in src.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, _) if src[i..].starts_with(op) => {
                return Some((&src[..i], &src[i + op.len()..]));
            }
            _ => {}
        }
    }
    None
}

fn operand(token: &str, scope: &Scope) -> Result<Value, String> {
    let t = token.trim();
    if t.len() >= 2
        && (t.starts_with('\'') && t.ends_with('\'') || t.starts_with('"') && t.ends_with('"'))
    {
        return Ok(Value::String(t[1..t.len() - 1].to_owned()));
    }
    if let Ok(n) = t.parse::<f64>() {
        return Ok(serde_json::json!(n));
    }
    match t {
        "true" => return Ok(Value::Bool(true)),
        "false" => return Ok(Value::Bool(false)),
        "null" => return Ok(Value::Null),
        _ => {}
    }
    Ok(scope.lookup(t).cloned().unwrap_or(Value::Null))
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn compare(l: &Value, op: &str, r: &Value) -> bool {
    match op {
        "contains" => match l {
            Value::Array(items) => items.iter().any(|i| as_text(i) == as_text(r)),
            other => as_text(other).contains(&as_text(r)),
        },
        "==" | "!=" => {
            let eq = match (number(l), number(r)) {
                (Some(a), Some(b)) => a == b,
                _ => as_text(l) == as_text(r),
            };
            (op == "==") == eq
        }
        _ => match (number(l), number(r)) {
            (Some(a), Some(b)) => match op {
                ">" => a > b,
                "<" => a < b,
                ">=" => a >= b,
                _ => a <= b,
            },
            _ => false,
        },
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scope_with(vars: &[(&str, Value)]) -> (BTreeMap<String, Value>, BTreeMap<String, Value>) {
        let inputs = BTreeMap::from([("email".to_string(), json!("a@b.c"))]);
        let vars = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        (inputs, vars)
    }

    #[test]
    fn renders_templates() {
        let (i, v) = scope_with(&[("n", json!(3)), ("user", json!({"name": "Ann"}))]);
        let s = Scope {
            inputs: &i,
            vars: &v,
            builtins: None,
            secrets: None,
        };
        assert_eq!(
            render("{{inputs.email}} #{{ n }} {{user.name}}", &s).unwrap(),
            "a@b.c #3 Ann"
        );
        assert!(render("{{missing}}", &s).is_err());
    }

    #[test]
    fn renders_log_lines() {
        let (i, v) = scope_with(&[("title", json!("Hi")), ("empty", json!(""))]);
        let s = Scope {
            inputs: &i,
            vars: &v,
            builtins: None,
            secrets: None,
        };
        assert_eq!(
            render_log("{{title}} for {{inputs.email}}", &s).as_deref(),
            Some("Hi for a@b.c")
        );
        assert_eq!(render_log("{{title}} {{missing}}", &s), None);
        assert_eq!(render_log("{{title}} {{empty}}", &s), None);
        assert_eq!(
            render_log("{{title}}, page {{page?}}", &s).as_deref(),
            Some("Hi, page ")
        );
        assert_eq!(render_log("plain text", &s).as_deref(), Some("plain text"));
        assert_eq!(render_log("{{broken", &s), None);
    }

    #[test]
    fn evaluates_conditions() {
        let (i, v) = scope_with(&[("heading", json!("Example Domain")), ("n", json!(2))]);
        let s = Scope {
            inputs: &i,
            vars: &v,
            builtins: None,
            secrets: None,
        };
        assert!(condition("heading != ''", &s).unwrap());
        assert!(condition("heading contains 'Example'", &s).unwrap());
        assert!(condition("n >= 2", &s).unwrap());
        assert!(!condition("n > 2", &s).unwrap());
        assert!(condition("inputs.email == \"a@b.c\"", &s).unwrap());
        assert!(!condition("nothing", &s).unwrap());
        assert!(condition("'a == b' == 'a == b'", &s).unwrap());
    }
}
